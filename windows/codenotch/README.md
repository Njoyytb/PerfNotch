# PerfNotch

PerfNotch est une pastille noire collée à un bord de l'écran Windows, sans droits
administrateur, qui affiche l'utilisation du processeur, de la mémoire et du
processeur graphique dans trois anneaux, et, dans quatre autres onglets, les
débits montant, descendant et la latence réseau, la température du GPU NVIDIA,
l'espace des disques (internes et externes) et la batterie (de l'appareil et des
appareils Bluetooth Low Energy connectés).

Le projet est basé sur **Codenotch de vinzdg** (<https://github.com/vinzdg/codenotch>),
sous licence MIT. La base visuelle et le comportement de la pastille Windows
(fenêtre transparente sans bordure toujours au premier plan, placement sur les
quatre bords, déplacement le long du bord, carte de détail, orbe de réglages,
icône de zone de notification, plein écran) sont conservés.

## Indicateurs (v1)

| Indicateur | Source Windows | Sans admin | Mesure |
|---|---|---|---|
| `cpu` | `GetSystemTimes` | oui | delta entre deux relevés espacés d'une seconde, normalisé sur les cœurs logiques |
| `ram` | `GlobalMemoryStatusEx` | oui | `(total - disponible) / total` |
| `gpu` | compteurs PDH `GPU Engine(*)\Utilization Percentage`, `GPU Adapter Memory(*)\Dedicated Usage` et adaptateurs DXGI | oui | somme de tous les moteurs, plafonnée à 100 % ; mémoire vidéo dédiée si disponible |
| `net_down` | `GetIfTable2` (compteurs `InOctets` des interfaces matérielles actives) | oui | débit descendant en Mb/s, échelle d'anneau par puissance de dix (10 / 100 / 1 000 / 10 000) ; pic et total depuis le lancement dans la carte |
| `net_up` | `GetIfTable2` (`OutOctets`) | oui | débit montant en Mb/s, même échelle ; pic et total dans la carte |
| `net_ping` | `IcmpSendEcho` vers `1.1.1.1`, sur un fil à part (une requête par seconde) | oui | latence en ms (anneau plein à 200 ms, orange dès 50 ms, rouge au-delà de 150 ms) ; gigue et cible dans la carte |
| `gpu_temp` | NVAPI (`nvapi64.dll`, chargé à l'exécution, aucune installation ni droit admin), sur un fil à part (relevé toutes les 2 s environ : l'appel au pilote prend quelques centaines de ms) | oui | température du cœur du GPU NVIDIA en °C (anneau plein à 100 °C, orange dès 70 °C, rouge au-delà de 85 °C) ; carte et capteur dans la carte ; `—` sans carte NVIDIA ou si le capteur ne répond pas |
| `disk_*` (`C:`, `D:`…) | `GetLogicalDrives`, `GetDriveTypeW`, `GetDiskFreeSpaceExW`, `DeviceIoControl(IOCTL_STORAGE_QUERY_PROPERTY)` | oui | un anneau par disque, espace utilisé en % (orange dès 80 %, rouge au-delà de 90 %) ; utilisé, libre, total et type (interne ou externe, bus NVMe, SATA, USB…) dans la carte. Un disque est externe s'il est amovible ou branché en USB, SD ou FireWire : un SSD USB externe est ainsi reconnu. Disque système en premier, puis les autres internes, puis les externes |
| `battery` | `GetSystemPowerStatus` | oui | niveau de la batterie de l'appareil en % (orange à 20 % ou moins, rouge à 10 % ou moins) ; état, alimentation et temps restant dans la carte (Windows ne donne ce temps que hors secteur : sur secteur, aucune ligne de temps n'est affichée) ; `—` sans batterie ou sans pourcentage |
| `battery_bt_*` | WinRT : Bluetooth LE, service GATT Battery Service (`0x180F`, niveau `0x2A19`) | oui | un anneau par appareil Bluetooth Low Energy connecté qui expose le service batterie (balayage toutes les 20 s sur un fil à part) ; nom de l'appareil dans la carte. Les appareils sans ce service (casques Bluetooth classiques, téléphones) ne sont pas listés |

Les trois premiers forment l'onglet principal (`main`), les trois suivants
l'onglet réseau (`network`), `gpu_temp` l'onglet température (`temperature`), les
disques l'onglet stockage (`storage`) et la batterie l'onglet batterie
(`battery`). Les seuils de couleur par défaut sont vert en dessous de 60 %,
orange de 60 à 85 %, rouge au-dessus de 85 % ; chaque indicateur peut fixer les
siens. Si une mesure manque, la pastille affiche `—` et l'anneau reste vide ;
aucune valeur n'est inventée (le premier relevé de débit ne sert que de base,
comme pour le CPU).

Par défaut, un clic sur un anneau ouvre sa carte de détail (utilisation, cœurs,
mémoire utilisée sur le total). Un second clic sur le même anneau la ferme, et
un clic sur un autre anneau la déplace. Le réglage **Carte de détail** dans
Réglages > Apparence permet de revenir au survol ; le choix est mémorisé dans
`config.json` (`details_on_click`).

La pastille affiche un onglet à la fois. La molette au-dessus de la pastille
passe à l'onglet suivant ou précédent (la carte garde son propre défilement et
se ferme au changement d'onglet). L'onglet principal, CPU / RAM / GPU, s'affiche
en premier par défaut ; le réglage **Onglet par défaut** dans Réglages >
Apparence permet de choisir celui qui s'affiche au démarrage (`default_tab`
dans `config.json`). Le changement d'onglet à la molette ne modifie pas ce
choix.

## Contrat et registre

Chaque indicateur implémente `Indicator` et renvoie un `Reading`
(`src/indicators/mod.rs`) :

- `value: Option<f64>`, `max`, `unit`, `text`
- `severity: normal | warning | critical` (calculée par seuils, 60 / 85 par défaut)
- `details: Vec<Detail>` (libellé, valeur), `tab`, `thresholds`, `needs_admin`, `description`

Le registre unique est `Registry::active()` dans `src/indicators/mod.rs`. Les onglets
sont listés dans `TABS` (`main`, `network`, `temperature`, `storage`, `battery`,
`main` en premier) ; chaque indicateur nomme son onglet avec `Indicator::tab()`
(`main` par défaut). Les indicateurs qui suivent le matériel branché (disques,
appareils Bluetooth) viennent de groupes dynamiques (`DynamicGroup`) interrogés
à chaque cycle : un disque ou un appareil qui apparaît ou disparaît ajoute ou
retire son anneau sans redémarrer. L'interface
(`ui/notch.html`, `ui/settings.html`, `ui/carry.html`) ne code en dur aucun
indicateur ni aucun onglet : elle dessine uniquement ce que le snapshot JSON du
registre lui envoie (identifiant, libellé, onglet, texte, valeur/max, sévérité,
détails) et la liste `get_tabs`. Ajouter un indicateur revient à créer un
fichier dans `src/indicators/` et à l'ajouter au registre.

Un indicateur factice `disque` (`src/indicators/disque.rs`, compilé seulement pour
les tests) est ajouté au registre dans `the_dummy_indicator_joins_the_registry_without_touching_the_interface`,
qui vérifie aussi qu'aucun nom d'indicateur n'apparaît dans les pages.

## Compiler et lancer

Prérequis : Rust stable et WebView2 (présent par défaut sur Windows 11).

```sh
cd windows/codenotch
cargo build
cargo test
cargo run
```

La configuration est enregistrée dans `%APPDATA%\PerfNotch\config.json`.
Le menu clic droit de la pastille propose uniquement **Quitter**. Le menu de
l'icône de notification liste les indicateurs, **Settings…** et **Quit PerfNotch**.

## Licence

MIT — voir [`LICENSE`](LICENSE). Basé sur Codenotch de vinzdg
(<https://github.com/vinzdg/codenotch>), MIT.
