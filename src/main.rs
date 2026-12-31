use bulletbot_kit::{Error as BookError, PaperSpot, SyntheticFeed};
use std::fs::{self, File};
use std::io::{Read, Write};

const INITIAL_BALANCE: i64 = 1_000_000;
const FEE_BPS: i64 = 10;
const MAX_POSITION: i64 = 10;
const MAX_ORDER_NOTIONAL: i64 = 1_000;
const MAX_DRAWDOWN_BPS: i64 = 500;
const BUY_QTY: i64 = 10;
const SELL_QTY: i64 = 5;
const DEMO_PRICES: usize = 12;
const MAX_CSV_BYTES: usize = 1024 * 1024;

fn main() {
    if let Err(message) = run_cli() {
        eprintln!("error: {message}");
        std::process::exit(2);
    }
}

fn run_cli() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let output = run_args(&args)?;
    std::io::stdout()
        .write_all(output.as_bytes())
        .map_err(|error| format!("write stdout: {error}"))
}

fn run_args(args: &[String]) -> Result<String, String> {
    match args {
        [] => demo(),
        [command] if matches!(command.as_str(), "--help" | "-h" | "help") => Ok(usage()),
        [command] if command.as_str() == "demo" => demo(),
        [command, path] if command.as_str() == "replay" => replay_file(path.as_str()),
        _ => Err(usage()),
    }
}

fn usage() -> String {
    concat!(
        "BulletBot Kit offline paper-trading demo; no real trades.\n",
        "usage: bulletbot-kit [demo] | bulletbot-kit replay <csv> | bulletbot-kit --help\n",
        "CSV: timestamp,price rows (optional header), nonnegative strictly increasing timestamps,\n",
        "positive integer prices, maximum 1 MiB.\n"
    )
    .to_string()
}

fn book_error(error: BookError) -> String {
    format!("{error:?}")
}

fn new_book(price: i64) -> Result<PaperSpot, String> {
    PaperSpot::new(
        INITIAL_BALANCE,
        price,
        FEE_BPS,
        MAX_POSITION,
        MAX_DRAWDOWN_BPS,
    )
    .and_then(|book| book.with_max_order_notional(MAX_ORDER_NOTIONAL))
    .map_err(book_error)
}

fn demo() -> Result<String, String> {
    let mut feed = SyntheticFeed::new(42, 100).map_err(book_error)?;
    let mut prices = Vec::with_capacity(DEMO_PRICES);
    prices.push(feed.price());
    for _ in 1..DEMO_PRICES {
        prices.push(feed.advance());
    }
    simulate(&prices, "offline synthetic demo; no real trades")
}

fn replay_file(path: &str) -> Result<String, String> {
    // Check before opening so a FIFO cannot block the replay command.
    let metadata = fs::metadata(path).map_err(|error| format!("stat {path}: {error}"))?;
    if !metadata.file_type().is_file() {
        return Err(format!("replay path is not a regular file: {path}"));
    }
    let file = File::open(path).map_err(|error| format!("open {path}: {error}"))?;
    let mut bytes = Vec::new();
    let mut limited = file.take(MAX_CSV_BYTES as u64 + 1);
    limited
        .read_to_end(&mut bytes)
        .map_err(|error| format!("read {path}: {error}"))?;
    replay(csv_text(&bytes)?)
}

fn csv_text(bytes: &[u8]) -> Result<&str, String> {
    if bytes.len() > MAX_CSV_BYTES {
        return Err(format!("CSV exceeds {MAX_CSV_BYTES} bytes"));
    }
    std::str::from_utf8(bytes).map_err(|_| "CSV is not valid UTF-8".to_string())
}

fn replay(text: &str) -> Result<String, String> {
    let prices = parse_csv(text)?;
    simulate(&prices, "offline CSV replay; no real trades")
}

fn parse_csv(text: &str) -> Result<Vec<i64>, String> {
    let mut prices = Vec::new();
    let mut previous_timestamp = None;

    for (index, raw_line) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw_line.trim();
        if line.is_empty() {
            return Err(format!("line {line_number}: empty row"));
        }
        if index == 0 && line == "timestamp,price" {
            continue;
        }

        let mut fields = line.split(',');
        let timestamp_text = fields.next().unwrap_or("").trim();
        let price_text = fields.next().unwrap_or("").trim();
        if fields.next().is_some() || timestamp_text.is_empty() || price_text.is_empty() {
            return Err(format!("line {line_number}: expected timestamp,price"));
        }
        let timestamp = timestamp_text
            .parse::<i64>()
            .map_err(|_| format!("line {line_number}: invalid timestamp"))?;
        if timestamp < 0 {
            return Err(format!("line {line_number}: timestamp must be nonnegative"));
        }
        let price = price_text
            .parse::<i64>()
            .map_err(|_| format!("line {line_number}: invalid price"))?;
        if price <= 0 {
            return Err(format!("line {line_number}: price must be positive"));
        }
        if let Some(previous) = previous_timestamp {
            if timestamp <= previous {
                return Err(format!(
                    "line {line_number}: timestamps must strictly increase"
                ));
            }
        }
        previous_timestamp = Some(timestamp);
        prices.push(price);
    }

    if prices.is_empty() {
        return Err("CSV has no price rows".to_string());
    }
    Ok(prices)
}

fn simulate(prices: &[i64], source: &str) -> Result<String, String> {
    if prices.is_empty() {
        return Err("no prices to simulate".to_string());
    }
    let book = new_book(prices[0])?;
    simulate_with_book(book, prices, source)
}

fn simulate_with_book(mut book: PaperSpot, prices: &[i64], source: &str) -> Result<String, String> {
    if prices.is_empty() {
        return Err("no prices to simulate".to_string());
    }
    let initial_cash = book.balance();
    let mut fees = 0_i128;
    let mut max_drawdown_bps = 0_i64;
    observe_drawdown(&book, &mut max_drawdown_bps)?;
    let mut output = format!("{source}\ninitial_balance={initial_cash}\n");

    for (index, &price) in prices.iter().enumerate() {
        if index > 0 {
            book.mark(price)
                .map_err(|error| format!("mark step {index}: {error:?}"))?;
            observe_drawdown(&book, &mut max_drawdown_bps)?;
        }

        let is_buy = index % 2 == 0;
        let (action, qty) = if is_buy {
            ("buy", BUY_QTY)
        } else {
            ("sell", SELL_QTY)
        };
        let pre_cash = book.balance();
        let gross = i128::from(qty)
            .checked_mul(i128::from(book.price()))
            .ok_or_else(|| "gross overflow".to_string())?;
        let result = if is_buy {
            book.buy(qty)
        } else {
            book.sell(qty)
        };
        let post_cash = book.balance();

        let outcome = match result {
            Ok(()) => {
                let fee = derived_fee(is_buy, pre_cash, post_cash, gross)?;
                fees = fees
                    .checked_add(fee)
                    .ok_or_else(|| "accumulated fees overflow".to_string())?;
                "fill".to_string()
            }
            Err(error) => format!("veto:{error:?}"),
        };
        // Trades can change equity through fees, so sample after them as well as marks.
        observe_drawdown(&book, &mut max_drawdown_bps)?;
        let equity = book.equity().map_err(book_error)?;
        output.push_str(&format!(
            "step={index} price={price} action={action} qty={qty} result={outcome} equity={equity}\n"
        ));
    }

    let final_equity = book.equity().map_err(book_error)?;
    let pnl = i128::from(final_equity) - i128::from(initial_cash);
    let position_value = i128::from(book.position())
        .checked_mul(i128::from(book.price()))
        .ok_or_else(|| "position value overflow".to_string())?;
    output.push_str(&format!(
        concat!(
            "cash={}\n",
            "position={}\n",
            "position_value={}\n",
            "fees_accumulated={}\n",
            "final_equity={}\n",
            "pnl={}\n",
            "max_drawdown_bps={}\n",
            "halted={}\n"
        ),
        book.balance(),
        book.position(),
        position_value,
        fees,
        final_equity,
        pnl,
        max_drawdown_bps,
        book.halted()
    ));
    Ok(output)
}

fn observe_drawdown(book: &PaperSpot, max_drawdown_bps: &mut i64) -> Result<(), String> {
    let current = book.drawdown_bps().map_err(book_error)?;
    *max_drawdown_bps = (*max_drawdown_bps).max(current);
    Ok(())
}

fn derived_fee(is_buy: bool, pre_cash: i64, post_cash: i64, gross: i128) -> Result<i128, String> {
    let pre = i128::from(pre_cash);
    let post = i128::from(post_cash);
    let fee = if is_buy {
        pre.checked_sub(post)
            .and_then(|value| value.checked_sub(gross))
    } else {
        gross
            .checked_add(pre)
            .and_then(|value| value.checked_sub(post))
    }
    .ok_or_else(|| "fee derivation overflow".to_string())?;
    if fee < 0 {
        return Err("derived fee is negative".to_string());
    }
    Ok(fee)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_csv_is_rejected() {
        for input in [
            "",
            "timestamp,price\n",
            "-1,100\n",
            "1,100\n1,101\n",
            "2,100\n1,101\n",
            "1,0\n",
            "1,-1\n",
            "1,100\n2\n",
            "1,100,extra\n",
            "1,100\n\n2,101\n",
        ] {
            assert!(parse_csv(input).is_err(), "accepted invalid CSV: {input:?}");
        }
    }

    #[test]
    fn csv_size_and_utf8_are_checked() {
        let too_large = vec![b'1'; MAX_CSV_BYTES + 1];
        assert!(csv_text(&too_large).is_err());
        assert!(csv_text(&[0xff]).is_err());
    }

    #[test]
    fn replay_is_deterministic() {
        let input = include_str!("../fixtures/synthetic.csv");
        assert_eq!(replay(input).unwrap(), replay(input).unwrap());
    }

    #[test]
    fn demo_is_deterministic() {
        assert_eq!(demo().unwrap(), demo().unwrap());
    }

    #[test]
    fn max_drawdown_includes_trade_fees_and_survives_recovery() {
        let book = PaperSpot::new(2_000, 100, 100, 100, 10_000).unwrap();
        let output = simulate_with_book(book, &[100, 100, 200], "test").unwrap();

        assert!(output.contains("max_drawdown_bps=75\n"));
        assert!(output.contains("fees_accumulated=15\n"));
        assert!(output.contains("cash=1485\n"));
        assert!(output.contains("position=5\n"));
        assert!(output.contains("position_value=1000\n"));
        assert!(output.contains("final_equity=2485\n"));
        assert!(output.contains("pnl=485\n"));
    }

    #[test]
    fn help_succeeds() {
        let args = vec!["--help".to_string()];
        let output = run_args(&args).unwrap();
        assert!(output.contains("replay <csv>"));
        assert!(output.contains("no real trades"));
    }

    #[test]
    fn replay_rejects_non_regular_files() {
        let path = std::env::temp_dir().to_string_lossy().into_owned();
        assert!(replay_file(&path).is_err());
    }
}
