# PerfNotch

Pastille de performances pour Windows, basée sur **Codenotch de vinzdg**
(<https://github.com/vinzdg/codenotch>), sous licence MIT.

La pastille se colle à un bord de l'écran et montre l'état du PC dans cinq
onglets : Principal (CPU, RAM, GPU), Réseau (débits montant, descendant et
ping), Température (GPU NVIDIA), Stockage (disques internes et externes) et
Batterie (appareil et appareils Bluetooth Low Energy connectés). Aucun droit
administrateur n'est nécessaire.

L'application ne se construit et ne tourne que sur Windows.

## Structure

- `windows/codenotch/` : application Rust + Tauri 2 (WebView2), icônes et pages
  HTML de l'interface.
- `windows/Cargo.toml` : espace de travail Cargo et profil de publication.
- `cahier-des-charges.md` : cahier des charges de la v1.

Documentation détaillée : [`windows/codenotch/README.md`](windows/codenotch/README.md).

## Compiler et lancer

Prérequis : Rust stable et WebView2 (présent par défaut sur Windows 11).

```sh
cd windows/codenotch
cargo build --release
cargo test
cargo run
```

## Licence

MIT — voir [`LICENSE`](LICENSE). Basé sur Codenotch de vinzdg
(<https://github.com/vinzdg/codenotch>), MIT. Le portage Windows d'origine
porte sa propre licence MIT : [`windows/LICENSE`](windows/LICENSE) et
[`windows/codenotch/LICENSE`](windows/codenotch/LICENSE).
