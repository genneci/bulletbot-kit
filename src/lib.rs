//! BulletBot Kit — educational, std-only, checked-integer paper-trading spot simulation.
//!
//! Milestone 1: synthetic price feed, quote balance, long-only spot position, fees,
//! max-position and max-order-notional limits, mark-to-market equity and a terminal
//! drawdown halt. No network, no signing, no production code paths. Public balances
//! and prices are `i64`; intermediate ratio and fee math uses `i128`.

#![forbid(unsafe_code)]

/// Basis-points denominator (1% = 100 bps).
pub const BPS: i64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Overflow,
    InsufficientFunds,
    InsufficientPosition,
    MaxPositionExceeded,
    MaxOrderNotionalExceeded,
    Halted,
    InvalidArgument,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Deterministic synthetic price feed (xorshift64* random walk). Educational only.
#[derive(Debug, Clone)]
pub struct SyntheticFeed {
    state: u64,
    price: i64,
}

impl SyntheticFeed {
    pub fn new(seed: u64, start_price: i64) -> Result<Self> {
        if seed == 0 || start_price <= 0 {
            return Err(Error::InvalidArgument);
        }
        Ok(Self {
            state: seed,
            price: start_price,
        })
    }

    pub fn price(&self) -> i64 {
        self.price
    }

    /// Advance one tick; the step is bounded by +/-2% of the current price, floored at 1.
    pub fn advance(&mut self) -> i64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        let r = (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as i64;
        let bound = (self.price / 50).max(1);
        let step = r % (2 * bound + 1) - bound;
        self.price = self.price.saturating_add(step).max(1);
        self.price
    }
}

/// Checked-integer paper-trading spot book. Long-only; the drawdown halt is terminal.
#[derive(Debug, Clone)]
pub struct PaperSpot {
    price: i64,
    balance: i64,
    position: i64,
    fee_bps: i64,
    max_position: i64,
    max_order_notional: i64,
    peak_equity: i64,
    max_drawdown_bps: i64,
    halted: bool,
}

impl PaperSpot {
    pub fn new(
        balance: i64,
        price: i64,
        fee_bps: i64,
        max_position: i64,
        max_drawdown_bps: i64,
    ) -> Result<Self> {
        if balance < 0
            || price <= 0
            || !(0..=BPS).contains(&fee_bps)
            || max_position <= 0
            || !(0..=BPS).contains(&max_drawdown_bps)
        {
            return Err(Error::InvalidArgument);
        }
        Ok(Self {
            price,
            balance,
            position: 0,
            fee_bps,
            max_position,
            // Keep the original constructor compatible; configure a tighter cap with
            // `with_max_order_notional` when desired.
            max_order_notional: i64::MAX,
            peak_equity: balance,
            max_drawdown_bps,
            halted: false,
        })
    }

    /// Set a positive gross-notional limit for each buy or sell.
    pub fn with_max_order_notional(mut self, max_order_notional: i64) -> Result<Self> {
        if max_order_notional <= 0 {
            return Err(Error::InvalidArgument);
        }
        self.max_order_notional = max_order_notional;
        Ok(self)
    }

    pub fn price(&self) -> i64 {
        self.price
    }

    pub fn balance(&self) -> i64 {
        self.balance
    }

    pub fn position(&self) -> i64 {
        self.position
    }

    pub fn max_order_notional(&self) -> i64 {
        self.max_order_notional
    }

    pub fn halted(&self) -> bool {
        self.halted
    }

    /// Mark-to-market equity: balance + position * price.
    pub fn equity(&self) -> Result<i64> {
        self.equity_at(self.price)
    }

    /// Drawdown from the peak equity, in basis points, rounded down for display.
    pub fn drawdown_bps(&self) -> Result<i64> {
        let equity = self.equity()?;
        Self::drawdown_bps_for(equity, self.peak_equity)
    }

    /// Mark to a new price, refresh the equity high-water mark, and trip the
    /// terminal halt when drawdown exceeds `max_drawdown_bps`.
    pub fn mark(&mut self, new_price: i64) -> Result<i64> {
        if new_price <= 0 {
            return Err(Error::InvalidArgument);
        }
        let equity = self.equity_at(new_price)?;
        let (peak_equity, halted) = self.risk_after(equity)?;
        self.price = new_price;
        self.peak_equity = peak_equity;
        self.halted = halted;
        Ok(equity)
    }

    /// Advance a synthetic feed one tick and mark the book to the new price.
    /// If marking fails, neither the book nor the feed is changed.
    pub fn tick(&mut self, feed: &mut SyntheticFeed) -> Result<i64> {
        let mut advanced_feed = feed.clone();
        let price = advanced_feed.advance();
        let equity = self.mark(price)?;
        *feed = advanced_feed;
        Ok(equity)
    }

    /// Buy `qty` base units at the mark; the fee is charged in quote currency.
    pub fn buy(&mut self, qty: i64) -> Result<()> {
        self.ensure_active()?;
        if qty <= 0 {
            return Err(Error::InvalidArgument);
        }
        let new_position = self.position.checked_add(qty).ok_or(Error::Overflow)?;
        if new_position > self.max_position {
            return Err(Error::MaxPositionExceeded);
        }
        let gross = i128::from(qty)
            .checked_mul(i128::from(self.price))
            .ok_or(Error::Overflow)?;
        let gross_i64 = i64::try_from(gross).map_err(|_| Error::Overflow)?;
        if gross_i64 > self.max_order_notional {
            return Err(Error::MaxOrderNotionalExceeded);
        }
        let fee = self.fee(gross)?;
        let cost = gross.checked_add(fee).ok_or(Error::Overflow)?;
        if cost > i128::from(self.balance) {
            return Err(Error::InsufficientFunds);
        }
        let new_balance = i128::from(self.balance)
            .checked_sub(cost)
            .ok_or(Error::Overflow)?;
        let new_balance = i64::try_from(new_balance).map_err(|_| Error::Overflow)?;
        let new_equity = Self::equity_for(new_balance, new_position, self.price)?;
        let (peak_equity, halted) = self.risk_after(new_equity)?;

        // Commit only after every fallible calculation has succeeded.
        self.balance = new_balance;
        self.position = new_position;
        self.peak_equity = peak_equity;
        self.halted = halted;
        Ok(())
    }

    /// Sell `qty` base units at the mark; the fee is deducted from the proceeds.
    /// Sells remain available after a risk halt so the position can be reduced.
    pub fn sell(&mut self, qty: i64) -> Result<()> {
        if qty <= 0 {
            return Err(Error::InvalidArgument);
        }
        if qty > self.position {
            return Err(Error::InsufficientPosition);
        }
        let new_position = self.position.checked_sub(qty).ok_or(Error::Overflow)?;
        let gross = i128::from(qty)
            .checked_mul(i128::from(self.price))
            .ok_or(Error::Overflow)?;
        let gross_i64 = i64::try_from(gross).map_err(|_| Error::Overflow)?;
        if gross_i64 > self.max_order_notional {
            return Err(Error::MaxOrderNotionalExceeded);
        }
        let fee = self.fee(gross)?;
        let proceeds = gross.checked_sub(fee).ok_or(Error::Overflow)?;
        let new_balance = i128::from(self.balance)
            .checked_add(proceeds)
            .ok_or(Error::Overflow)?;
        let new_balance = i64::try_from(new_balance).map_err(|_| Error::Overflow)?;
        let new_equity = Self::equity_for(new_balance, new_position, self.price)?;
        let (peak_equity, halted) = self.risk_after(new_equity)?;

        // Commit only after every fallible calculation has succeeded.
        self.balance = new_balance;
        self.position = new_position;
        self.peak_equity = peak_equity;
        self.halted = halted;
        Ok(())
    }

    fn equity_at(&self, price: i64) -> Result<i64> {
        Self::equity_for(self.balance, self.position, price)
    }

    fn equity_for(balance: i64, position: i64, price: i64) -> Result<i64> {
        let value = i128::from(position)
            .checked_mul(i128::from(price))
            .ok_or(Error::Overflow)?;
        let equity = i128::from(balance)
            .checked_add(value)
            .ok_or(Error::Overflow)?;
        i64::try_from(equity).map_err(|_| Error::Overflow)
    }

    /// Calculate ceil(gross * fee_bps / BPS) without a wide intermediate product.
    fn fee(&self, gross: i128) -> Result<i128> {
        if gross < 0 {
            return Err(Error::InvalidArgument);
        }
        let denominator = i128::from(BPS);
        let fee_bps = i128::from(self.fee_bps);
        let whole = gross / denominator;
        let remainder = gross % denominator;
        let whole_fee = whole.checked_mul(fee_bps).ok_or(Error::Overflow)?;
        let remainder_numerator = remainder
            .checked_mul(fee_bps)
            .and_then(|value| value.checked_add(denominator - 1))
            .ok_or(Error::Overflow)?;
        let remainder_fee = remainder_numerator / denominator;
        whole_fee.checked_add(remainder_fee).ok_or(Error::Overflow)
    }

    fn drawdown_bps_for(equity: i64, peak_equity: i64) -> Result<i64> {
        if peak_equity <= 0 || equity >= peak_equity {
            return Ok(0);
        }
        let numerator = i128::from(peak_equity)
            .checked_sub(i128::from(equity))
            .and_then(|value| value.checked_mul(i128::from(BPS)))
            .ok_or(Error::Overflow)?;
        let drawdown = numerator
            .checked_div(i128::from(peak_equity))
            .ok_or(Error::Overflow)?;
        i64::try_from(drawdown).map_err(|_| Error::Overflow)
    }

    fn risk_after(&self, equity: i64) -> Result<(i64, bool)> {
        let peak_equity = self.peak_equity.max(equity);
        let drawdown_halt = self.drawdown_exceeds(equity, peak_equity)?;
        Ok((peak_equity, self.halted || drawdown_halt))
    }

    /// Compare the unrounded ratio so a small fee cannot disappear through truncation.
    fn drawdown_exceeds(&self, equity: i64, peak_equity: i64) -> Result<bool> {
        if peak_equity <= 0 || equity >= peak_equity {
            return Ok(false);
        }
        let drawdown = i128::from(peak_equity)
            .checked_sub(i128::from(equity))
            .and_then(|value| value.checked_mul(i128::from(BPS)))
            .ok_or(Error::Overflow)?;
        let limit = i128::from(self.max_drawdown_bps)
            .checked_mul(i128::from(peak_equity))
            .ok_or(Error::Overflow)?;
        Ok(drawdown > limit)
    }

    fn ensure_active(&self) -> Result<()> {
        if self.halted {
            Err(Error::Halted)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> PaperSpot {
        // 1_000_000 quote units, mark 100, 10 bps fee, max position 1_000, 5% max drawdown.
        PaperSpot::new(1_000_000, 100, 10, 1_000, 500).unwrap()
    }

    #[test]
    fn buy_charges_gross_plus_fee() {
        let mut b = book();
        b.buy(10).unwrap();
        assert_eq!(b.position(), 10);
        // gross = 10 * 100 = 1_000, fee = ceil(1_000 * 10 / 10_000) = 1.
        assert_eq!(b.balance(), 1_000_000 - 1_001);
        assert_eq!(b.equity().unwrap(), 999_999);
    }

    #[test]
    fn sell_returns_gross_minus_fee() {
        let mut b = book();
        b.buy(10).unwrap();
        b.sell(10).unwrap();
        assert_eq!(b.position(), 0);
        // One fee of 1 paid on each side.
        assert_eq!(b.balance(), 1_000_000 - 2);
    }

    #[test]
    fn enforces_limits_and_arguments() {
        let mut b = book();
        assert_eq!(b.buy(1_001), Err(Error::MaxPositionExceeded));
        assert_eq!(b.buy(0), Err(Error::InvalidArgument));
        assert_eq!(b.sell(1), Err(Error::InsufficientPosition));
        assert_eq!(b.sell(-5), Err(Error::InvalidArgument));

        let mut poor = PaperSpot::new(1_000, 100, 0, 1_000, 500).unwrap();
        assert_eq!(poor.buy(11), Err(Error::InsufficientFunds));

        assert_eq!(
            PaperSpot::new(-1, 100, 0, 1_000, 500).unwrap_err(),
            Error::InvalidArgument
        );
        assert_eq!(
            PaperSpot::new(1_000, 0, 0, 1_000, 500).unwrap_err(),
            Error::InvalidArgument
        );
        assert_eq!(
            PaperSpot::new(1_000, 100, BPS + 1, 1_000, 500).unwrap_err(),
            Error::InvalidArgument
        );
        assert_eq!(
            PaperSpot::new(1_000, 100, 0, 0, 500).unwrap_err(),
            Error::InvalidArgument
        );
    }

    #[test]
    fn mark_to_market_tracks_price() {
        let mut b = book();
        b.buy(10).unwrap();
        assert_eq!(b.mark(120).unwrap(), 998_999 + 1_200);
        assert_eq!(b.mark(80).unwrap(), 998_999 + 800);
        assert!(!b.halted());
    }

    #[test]
    fn drawdown_halt_is_terminal_but_sells_remain_available() {
        let mut b = PaperSpot::new(1_000_000, 100, 0, 10_000, 500).unwrap();
        b.buy(1_000).unwrap();
        assert_eq!(b.equity().unwrap(), 1_000_000);

        b.mark(90).unwrap();
        assert_eq!(b.drawdown_bps().unwrap(), 100);
        assert!(!b.halted());

        b.mark(40).unwrap(); // drawdown 600 bps > 500 bps limit.
        assert!(b.halted());
        assert_eq!(b.buy(1), Err(Error::Halted));

        b.sell(1).unwrap();
        assert_eq!(b.position(), 999);
        assert!(b.halted());

        b.mark(200).unwrap(); // Recovery does not lift the halt.
        assert!(b.halted());
        assert_eq!(b.buy(1), Err(Error::Halted));
    }

    #[test]
    fn checked_math_rejects_overflow_without_partial_updates() {
        let mut b = PaperSpot::new(1_000_000, 100, 0, i64::MAX, 500).unwrap();
        let before = b.clone();
        assert_eq!(b.buy(i64::MAX), Err(Error::Overflow));
        assert_eq!(b.balance(), before.balance());
        assert_eq!(b.position(), before.position());
        assert_eq!(b.price(), before.price());
        assert_eq!(b.halted(), before.halted());

        let mut c = PaperSpot::new(1_000, 1, 0, i64::MAX, BPS).unwrap();
        c.buy(1_000).unwrap();
        let before = c.clone();
        assert_eq!(c.mark(i64::MAX), Err(Error::Overflow));
        assert_eq!(c.balance(), before.balance());
        assert_eq!(c.position(), before.position());
        assert_eq!(c.price(), before.price());
        assert_eq!(c.halted(), before.halted());
    }

    #[test]
    fn feed_is_deterministic_and_positive() {
        let mut a = SyntheticFeed::new(42, 100).unwrap();
        let mut b = SyntheticFeed::new(42, 100).unwrap();
        for _ in 0..8 {
            let pa = a.advance();
            assert_eq!(pa, b.advance());
            assert!(pa > 0);
        }
        assert_eq!(
            SyntheticFeed::new(0, 100).unwrap_err(),
            Error::InvalidArgument
        );
        assert_eq!(
            SyntheticFeed::new(1, 0).unwrap_err(),
            Error::InvalidArgument
        );
    }

    #[test]
    fn tick_marks_book_to_feed() {
        let mut feed = SyntheticFeed::new(7, 100).unwrap();
        let mut b = book();
        let equity = b.tick(&mut feed).unwrap();
        assert_eq!(b.price(), feed.price());
        assert_eq!(equity, b.equity().unwrap());
    }

    #[test]
    fn fees_round_up_and_fee_drawdown_can_halt_buys() {
        let mut b = PaperSpot::new(1_000, 100, 1, 10, 0).unwrap();
        b.buy(1).unwrap();
        // gross = 100; ceil(100 * 1 / 10_000) = 1, not zero.
        assert_eq!(b.balance(), 899);
        assert_eq!(b.equity().unwrap(), 999);
        assert!(b.halted());
        assert_eq!(b.buy(1), Err(Error::Halted));

        // The halt blocks buys, not risk-reducing sells; this fee also rounds up.
        b.sell(1).unwrap();
        assert_eq!(b.balance(), 998);
        assert_eq!(b.position(), 0);
        assert!(b.halted());
    }

    #[test]
    fn max_order_notional_is_configurable_and_atomic() {
        let mut b = book().with_max_order_notional(1_000).unwrap();
        assert_eq!(b.max_order_notional(), 1_000);
        assert_eq!(b.buy(11), Err(Error::MaxOrderNotionalExceeded));
        assert_eq!(b.balance(), 1_000_000);
        assert_eq!(b.position(), 0);

        b.buy(10).unwrap();
        b.mark(200).unwrap();
        let before = b.clone();
        assert_eq!(b.sell(10), Err(Error::MaxOrderNotionalExceeded));
        assert_eq!(b.balance(), before.balance());
        assert_eq!(b.position(), before.position());
        assert_eq!(b.price(), before.price());
        assert_eq!(b.equity().unwrap(), before.equity().unwrap());

        assert_eq!(
            book().with_max_order_notional(0).unwrap_err(),
            Error::InvalidArgument
        );
        assert_eq!(
            book().with_max_order_notional(-1).unwrap_err(),
            Error::InvalidArgument
        );
    }

    #[test]
    fn wide_fee_and_ratio_math_avoid_intermediate_overflow() {
        let b = PaperSpot::new(1, 1, BPS, 1, BPS).unwrap();
        let gross = i128::from(i64::MAX) * i128::from(i64::MAX);
        assert_eq!(b.fee(gross).unwrap(), gross);

        let mut c = PaperSpot::new(i64::MAX, i64::MAX, 0, 1, BPS).unwrap();
        c.buy(1).unwrap();
        assert_eq!(c.mark(1).unwrap(), 1);
        assert_eq!(c.drawdown_bps().unwrap(), 9_999);
        assert!(!c.halted());
    }

    #[test]
    fn failed_tick_leaves_feed_and_book_unchanged() {
        let mut feed = SyntheticFeed::new(7, i64::MAX).unwrap();
        let mut b = PaperSpot::new(1_000, 1, 0, i64::MAX, BPS).unwrap();
        b.buy(1_000).unwrap();
        let old_feed = feed.clone();
        let old_book = b.clone();

        assert_eq!(b.tick(&mut feed), Err(Error::Overflow));
        assert_eq!(feed.state, old_feed.state);
        assert_eq!(feed.price(), old_feed.price());
        assert_eq!(b.price(), old_book.price());
        assert_eq!(b.balance(), old_book.balance());
        assert_eq!(b.position(), old_book.position());
        assert_eq!(b.halted(), old_book.halted());
    }
}
