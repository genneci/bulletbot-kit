# BulletBot Kit

Un socle Rust léger et sans dépendance pour expérimenter des algorithmes de
simulation de trading, sans compte d'exchange, portefeuille, clé ni réseau.
[English documentation](README.md).

**Simulateur éducatif uniquement, ni bot réel ni conseil financier.** Aucune
promesse de rentabilité. Les données de démonstration sont synthétiques ; aucune
stratégie privée ni historique de compte n'est fourni.

## Fonctionnalités

- Prix synthétiques reproductibles, solde et position en unités entières.
- Arithmétique vérifiée : erreurs et débordements sont rejetés avant modification
  du portefeuille. Frais simulés arrondis à l'unité supérieure.
- Modèle spot long-only, plafond de position, montant notionnel maximum facultatif,
  arrêt définitif des achats lorsque le drawdown dépasse la limite. Les ventes
  visant à réduire l'exposition restent possibles, dans la limite notionnelle et
  de la position disponible.
- Valorisation au marché, drawdown en points de base. Ni liquidité, ni slippage,
  ni funding, levier, liquidation, exécution de carnet ou transaction réelle.

## Démarrage

Installer Rust stable, puis exécuter depuis la racine du dépôt :

```sh
cargo test --offline --all-targets
cargo fmt --check
cargo clippy --offline --all-targets -- -D warnings
```

`PaperSpot` gère les états du portefeuille simulé ; `SyntheticFeed` produit les
prix reproductibles ; `Error` représente les rejets et erreurs. Choisir les
échelles entières des unités de cotation et de quantité avant utilisation. Le
notionnel brut est prix × quantité dans ces unités. Frais et seuil de drawdown
s'expriment en points de base (10 000 pb = 100 %).

Le dépôt ne doit pas introduire de modes de paiement ou de trading réels.
Contributions : [CONTRIBUTING.md](CONTRIBUTING.md), sécurité : [SECURITY.md](SECURITY.md).
Code original sous licence [MIT](LICENSE), sans code de dépendance incorporé.

## Exécuter le simulateur

```sh
cargo run --offline -- demo
cargo run --offline -- replay fixtures/synthetic.csv
cargo run --offline -- --help
```

Le rejeu lit un fichier CSV régulier UTF-8 d'au plus 1 Mio, deux colonnes
`timestamp,price`, en-tête facultatif, timestamps entiers croissants et
non négatifs, prix entiers positifs. Les ordres alternés illustrent les
exécutions et vetos de risque, et ne constituent pas une stratégie recommandée.
Le rapport indique solde, position, valeur de position, frais, PnL total valorisé
et drawdown maximal observé (arrondi à l'entier inférieur en points de base ;
les très petits mouvements peuvent apparaître à zéro). La démonstration et le
CSV sont conçus pour exercer le moteur, pas pour estimer un rendement.

Le moteur limite les ordres mais ne simule pas la liquidité réelle. Le CLI
utilise des limites d'exemple fixes. Une erreur ou un arrêt interrompt le rejeu
en mémoire. Ce projet n'est ni un moteur de risque de production ni un connecteur
d'exchange.
