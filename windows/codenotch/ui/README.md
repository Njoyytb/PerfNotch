# PerfNotch UI

Interface WebView2 de PerfNotch, en HTML, CSS, SVG et JavaScript simple.

## Pages

- **notch.html** : pastille principale. Elle dessine un anneau par indicateur à
  partir du snapshot JSON du registre Rust (`get_indicators`, événement
  `indicators`) : pourcentage au centre, libellé court dessous, couleur selon la
  sévérité (`normal` / `warning` / `critical`), anneau vide et `—` si la mesure
  manque. La carte de détail affiche le libellé, le texte et les lignes de
  détails fournis par le snapshot ; par défaut elle s'ouvre au clic sur un
  anneau (second clic pour la fermer, clic sur un autre anneau pour la déplacer),
  et le réglage `details_on_click` la fait ouvrir au survol à la place. Les
  onglets viennent de `get_tabs` et du champ `tab` de chaque snapshot : la
  molette au-dessus de la pastille passe d'un onglet à l'autre, et l'onglet
  affiché au démarrage suit `ui_flags.default_tab` (réglage « Onglet par
  défaut »). Les onglets et leurs anneaux (y compris un par disque ou par
  appareil Bluetooth) sont entièrement pilotés par les données du registre.
  Aucun indicateur ni onglet n'est nommé ni stylé dans la page. La
  mécanique de pastille est
  conservée : quatre bords, déplacement le long du bord (Alt + glisser ou points
  de préhension), orbe de réglages, repli « Show on hover », mode plein écran,
  anticipation et styles de bordure.
- **settings.html** : réglages en deux onglets, Apparence (affichage, carte de
  détail, onglet par défaut, plein écran, pilule adaptative, taille, thème,
  anticrénelage, bordure, bord, écran, recentrage) et Général (icône de zone de notification, langue,
  version, dossier de données, crédit à Codenotch).
- **carry.html** : surcouche dessinée pendant le déplacement de la pastille le
  long du bord de l'écran ; elle reprend les mêmes cellules et la même palette
  que `notch.html`.

## Anti-aliasing et bordure

Les réglages de la page s'appliquent aux deux pages :

- **Borders anti-aliasing** (`antialias_border`) : `off`, `subpixel`, `vector`
  (contour SVG continu), `ssaa` (4x), `ssaa8x` (8x), `ultra`.
- **Content anti-aliasing** (`antialias_internal`) : `off`, `subpixel`, `ssaa`,
  `ssaa8x`, `ultra`.
- **Border thickness** : 0 à 3 px (`--edge-w`).
- **Border opacity** : 0 à 100 %.
- **Border colour** : couleur de `--edge` et `--rest-edge`.
- **Open edge** : le côté de la pastille contre le bord de l'écran n'a pas de
  trait.

## Palette et tests

`notch.html` définit deux palettes (`dark` et `light`) avec exactement les mêmes
noms de variables ; `main.rs` vérifie qu'elles déclarent les mêmes noms et que
les largeurs de conception (`DESIGN_W_UPRIGHT=360`, `DESIGN_W_FLAT=650`)
correspondent aux fenêtres Rust. Le test du registre vérifie qu'aucun nom
d'indicateur n'est écrit en dur dans `notch.html`, `settings.html` ou
`carry.html`.
