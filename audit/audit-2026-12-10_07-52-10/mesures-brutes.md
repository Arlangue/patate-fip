# Mesures brutes — audit d'optimisation `patate-fip`

> Journal des chiffres relevés pendant l'audit, y compris les passes bruitées.
> Toutes les mesures finales portent sur le commit **`22876a5`** et sur le
> binaire `target/release/patate-fip.exe`.
>
> Emplacement : `audit/audit-2026-12-10_07-52-10/mesures-brutes.md`
> Rapport associé : `audit-2026-12-10_07-52-10.md` (même dossier).

## 1. Contexte

| Élément | Valeur |
| --- | --- |
| Date/heure de début | 2026-12-10 07:52:10 (heure locale) |
| Commit de départ | `d185195` |
| Commit finalement audité | `22876a5` (créé à 08:04:45, pendant l'audit) |
| État du dépôt | propre pendant les mesures ; retouches non commitées ensuite (flèches volume, libellés), sans effet sur les constats |
| Machine | Intel Core i5-11400H, 6 cœurs / 12 threads, 15,85 Go RAM |
| OS | Windows 10 Pro 10.0.19045 |
| Toolchain | cargo 1.100.1, rustc 1.100.1, clippy 0.1.100 |

## 2. Qualité de base (HEAD)

```
cargo clippy --all-targets   -> 0 warning
cargo test                   -> 30 tests, 0 échec, 0,00 s
cargo build --release        -> OK
```

## 3. Taille, build, démarrage

Binaire de référence : **3 385 856 octets** (3,23 Mo).

Compilations à froid, répertoires cibles séparés :

| Variante | Contenu | Taille (o) | Build (s) |
| --- | --- | --- | --- |
| A | référence HEAD | 3 385 856 | 43,2 |
| P | `clock_visible()` corrigé | 3 385 856 | 49,2 |
| B | features `ratatui`/`clap` minimales | 3 320 832 | 45,3 |
| C | `lto = true`, `codegen-units = 1`, `panic = "abort"` | 2 213 888 | 64,7 |
| D | P + aucun thread audio | 3 280 896 | 44,0 |
| E | P + périphérique ouvert à la 1re lecture | 3 389 952 | 46,5 |

Démarrage `--list`, 10 exécutions (binaire de référence) :
**moyenne 20,7 ms**, min 15,3 ms, max 32,0 ms, CPU ~0 ms.

`--now fip` : **127 ms** (aller-retour réseau) —
`Johnny Cash / Cocaine Blues / 3:16`.

## 4. Décodage audio (`--probe fip`, 4 s demandées)

| Run | Durée murale | CPU total | Audio décodé |
| --- | --- | --- | --- |
| 1 | 4 753 ms | *non lisible* (processus déjà sorti) | 873 217 échantillons (9,1 s) @ 48 kHz stéréo |
| 2 | 4 794 ms | 94 ms | 884 737 échantillons (9,2 s) |
| 3 | 4 534 ms | 78 ms | 847 873 échantillons (8,8 s) |

=> tout le pipeline (TLS + réseau + décodage + ouverture du périphérique)
consomme **≤ 2 % d'un cœur** pendant qu'il décode. Le décodeur n'est pas un
poste de coût.

## 5. Repos / prévisualisation (TUI, `--station fip`, sans lecture)

### 5.1 Fenêtres de 30 s (bruitées — conservées pour transparence)

| Variante | Run | CPU | Octets/s terminal | RSS (Mo) | Threads |
| --- | --- | --- | --- | --- | --- |
| A (référence) | 1 | 0,365 % | 73,1 | 20,4 | 19 |
| A | 2 | 0,417 % | 70,0 | 18,4 | 19 |
| P (redraw corrigé) | 1 | 0,729 % | 14,8 | 20,3 | 19 |
| P | 2 | 0,312 % | 14,7 | 18,2 | 19 |
| D (sans audio) | 1 | 0,000 % | 11,6 | 17,3 | 10 |
| D | 2 | 0,104 % | 86,7 | 15,1 | 10 |
| E (paresseux) | 1 | 0,885 % | 80,6 | 21,3 | 20 |
| E | 2 | 0,000 % | 26,1 | 13,6 | 11 |
| B (features) | 1 | 0,312 % | 28,0 | 18,9 | 19 |
| C (profil) | 1 | 0,156 % | 16,3 | 17,6 | 19 |

### 5.2 Fenêtres de 90 s (retenues)

| Variante | Run | CPU | Ticks CPU | RSS début → fin (Mo) | Threads début → fin |
| --- | --- | --- | --- | --- | --- |
| A (référence) | 1 | **0,278 %** | 16 | 16,59 → 16,57 | 19 → 13 |
| A | 2 | **0,174 %** | 10 | 16,57 → 16,61 | 19 → 13 |
| P (redraw corrigé) | 1 | 0,451 % | 26 | 16,6 | 19 → 13 |
| P | 2 | 0,521 % | 30 | 16,7 | 19 → 13 |
| D (sans audio) | 1 | **0,017 %** | 1 | 13,39 → 13,52 | 10 → 8 |
| D | 2 | **0,000 %** | 0 | 13,41 → 13,55 | 10 → 8 |
| E (paresseux) | 1 | **0,052 %** | 3 | 13,49 → 13,52 | 11 → 9 |

Lecture : la seule séparation nette et reproductible est **avec périphérique
audio** (A/P : 0,17–0,52 %, RSS 16,6 Mo, 19 threads) **contre sans** (D : 0–0,02 %,
RSS ~13,5 Mo, 10 threads ; E : 0,05 %, 11 threads). Le nombre de threads passe
de 19 à 13 au bout de ~5 s (threads HTTP/TLS transitoires qui se retirent),
mais le canal audio en garde ~8 en permanence.

### 5.3 Passes non concluantes

- **Redraw seul** : A (redraw 1 Hz) devrait coûter plus que P (sans redraw),
  or P mesure *plus* que A (0,45–0,52 % contre 0,17–0,28 %). L'écart est du
  bruit de mesure (15,6 ms de résolution, autres processus, ordonnancement des
  callbacks WASAPI). **Aucune conclusion CPU n'est tirée du redraw** ; seule la
  mesure d'octets (≈ 70 o/s contre ≈ 15 o/s) est retenue.
- Première campagne (sur `d185195`, fenêtres de 10 s) : 0,94 % vs 0,16 % et
  96 vs 12 o/s. Les chiffres CPU n'ont pas été reproduits sur HEAD et sont
  donc **abandonnés**. Le rapport 8× sur les octets, lui, se retrouve ici
  (70/15).

## 6. Trafic métadonnées

| Requête | Taille |
| --- | --- |
| `api.radiofrance.fr/livemeta/live/7/webrf_webradio_player` | 906 o |
| `api.radioking.io/widget/radio/radio-jockey/track/current` | 521 o |

`POLL_INTERVAL = 8 s` → **450 requêtes/h** (~408 Ko/h pour FIP).
`delayToRefresh` Radio France ≈ 70 000 ms → ~51 requêtes/h (≈ 46 Ko/h).
Le champ est lu puis ignoré (`let _refresh_hint = live.delay_to_refresh;`).

## 7. Dépendances

```
cargo tree --edges normal (crates uniques) -> 138
Cargo.lock                                 -> 3 229 lignes
Doublons                                   -> bitflags 1/2, syn 2/3,
                                              windows-link 0.2/0.101,
                                              windows-sys 0.61/0.101
```

Features par défaut inutilisées :

- `ratatui` : `all-widgets` (tire `time`), `macros` (tire `ratatui-macros`,
  `darling`, `syn 3`), `underline-color`.
- `clap` : `color` (tire `anstream`, `anstyle-wincon`, un second `windows-sys`
  0.101) et `suggestions` (tire `strsim`).
