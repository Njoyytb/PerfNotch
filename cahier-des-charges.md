# Pastille de performances pour Windows — cahier des charges

Application de bureau pour Windows, inspirée de
[Codenotch](https://github.com/vinzdg/codenotch) : une petite pastille noire
collée à un bord de l'écran qui montre l'état du PC en un coup d'œil.

Ce document décrit la version 1 et la façon de rendre l'ajout d'indicateurs
facile plus tard.

---

## 1. Objectif de la version 1

Afficher **trois anneaux** dans une pastille noire, collée à un bord de l'écran :

| Anneau | Ce qu'il montre | Couleur |
|---|---|---|
| **CPU** | Part du processeur utilisée, en % | Vert → orange → rouge |
| **RAM** | Part de la mémoire utilisée, en % | Vert → orange → rouge |
| **GPU** | Part de la carte graphique utilisée, en % | Vert → orange → rouge |

- L'anneau se remplit en proportion de l'utilisation.
- Au centre de l'anneau : le pourcentage. Sous l'anneau : le nom court
  (`CPU`, `RAM`, `GPU`).
- Vert en dessous de 60 %, orange de 60 à 85 %, rouge au-dessus.
- **Au survol** : une petite carte s'ouvre avec le détail.
  - CPU : utilisation en %, nombre de cœurs.
  - RAM : Go utilisés sur le total.
  - GPU : utilisation en %, mémoire vidéo utilisée sur le total (si Windows la donne).
- **Clic droit** sur la pastille : `Quitter`.
- **Clic gauche** sur un anneau : rien de spécial en v1 (la lecture est déjà en direct).

Hors périmètre de la v1 : températures, ventilateurs, réseau, ping, FPS,
disque, liste des programmes, réglages, installateur, démarrage avec Windows,
notifications. Tout cela viendra **sans refonte** grâce à l'architecture du
point 4.

---

## 2. La pastille

Même langage visuel que Codenotch :

- Fenêtre sans bordure, transparente, **toujours au premier plan**, sans icône
  dans la barre des tâches.
- Forme : pilule noire aux coins très arrondis, collée au bord de l'écran.
- **Placement** : bords haut, bas, gauche ou droit. Par défaut : en haut, centrée.
  Sur les bords haut et bas, les anneaux sont côte à côte. Sur les bords gauche
  et droit, ils sont empilés.
- **Déplacement** : glisser la pastille avec la souris le long du bord choisi.
  La position est mémorisée.
- Taille : environ 56 px par anneau, comme Codenotch.
- La pastille ne s'affiche que sur l'écran principal en v1.

---

## 3. Technique

- **Rust + Tauri 2**, avec WebView2 pour la partie dessin (HTML/SVG/CSS).
  C'est la même base que le portage Windows de Codenotch.
- **Aucun droit administrateur** nécessaire pour la v1.
- Source des mesures :
  - CPU : `GetSystemTimes` (temps processeur total), comparé à la lecture
    précédente, une fois par seconde.
  - RAM : `GlobalMemoryStatusEx` — `(total − disponible) / total`.
  - GPU : compteurs de performance Windows, catégorie `GPU Engine`
    (utilisation du moteur, tous moteurs confondus, plafonnée à 100 %).
- **Règle d'honnêteté** : si une mesure n'est pas disponible (compteur GPU
  absent, par exemple), l'anneau reste vide et affiche `—`. Jamais de valeur
  inventée.
- La pastille lit une mesure rafraîchie **toutes les 1 seconde**.
- Configuration et mémorisation dans `%APPDATA%\<nom-du-projet>\config.json`.

---

## 4. Architecture : ajouter un indicateur plus tard

C'est le point central de la demande. **Toute l'interface est générique** :
elle ne connaît aucun indicateur en particulier, seulement des « indicateurs »
qui suivent un contrat commun.

### 4.1 Le contrat

Chaque indicateur est un petit module qui fournit :

- `id` : nom unique, par exemple `cpu`, `ram`, `gpu`, `temp`, `net`, `ping`, `fps`.
- `label` : nom court affiché sous l'anneau (`CPU`, `TEMP`, `PING`…).
- `order` : position dans la pastille.
- `sample()` → une `Reading` :
  - `value` : nombre, ou `None` si la mesure n'est pas disponible ;
  - `max` : valeur qui remplit l'anneau (100 pour des %, 1 pour un booléen…) ;
  - `unit` : `%`, `°C`, `ms`, `Mo/s`… ;
  - `text` : texte affiché au centre de l'anneau (`42%`, `61°C`, `18 ms`);
  - `severity` : `normal`, `warning`, `critical` — ou calculée par défaut
    à partir des seuils ;
  - `details` : liste de lignes `(libellé, valeur)` pour la carte au survol.
- En option : `thresholds` (seuils orange / rouge), `needs_admin` (booléen),
  `description`.

### 4.2 Le registre

- Une liste unique, par exemple `src/indicators/mod.rs`, déclare les
  indicateurs actifs dans l'ordre d'affichage :
  `registry = [cpu(), ram(), gpu()]`.
- La pastille et la carte de survol dessinent **ce que le registre contient**.
  Aucune couleur, aucun libellé, aucun cas particulier n'est codé en dur pour
  `cpu`, `ram` ou `gpu` dans l'interface.
- Le contrat `Reading` est le même pour tous : la carte de survol n'affiche que
  le `text` et les `details` fournis. Ajouter un indicateur ne modifie donc
  ni le HTML, ni le CSS, ni la boucle de rafraîchissement.

### 4.3 Ajouter un indicateur : le mode d'emploi

1. Créer `src/indicators/<id>.rs` avec une structure qui implémente le contrat.
2. L'ajouter à la liste du registre.
3. C'est tout. L'anneau, la couleur, le texte et la carte de survol suivent.

Un indicateur qui a besoin de droits administrateur le déclare
(`needs_admin = true`). L'application le signale et le laisse vide tant que
les droits manquent, sans bloquer les autres.

### 4.4 Indicateurs prévus ensuite (pour vérifier que le contrat tient)

| Indicateur | Source | Contrainte |
|---|---|---|
| `temp` (température) | bibliothèque libre LibreHardwareMonitor | administrateur souvent requis |
| `fan` (ventilateurs) | LibreHardwareMonitor | dépend du matériel |
| `net` (débit montant / descendant) | compteurs d'interface Windows | aucune |
| `ping` | petit test vers un serveur réglable | réseau |
| `fps` | outil PresentMon (lecture du flux d'images du pilote graphique) | administrateur, jeux seulement |
| `disk` (activité et espace libre) | compteurs Windows | aucune |
| `top` (gros programmes) | liste des processus | aucune |

Chacun de ces indicateurs est un seul fichier plus une ligne dans le registre.

---

## 5. Critères de réussite de la v1

- L'application démarre sur Windows 11 sans droits administrateur.
- La pastille noire s'affiche au bord de l'écran, au-dessus des autres fenêtres,
  sans entrée dans la barre des tâches.
- Trois anneaux lisibles : CPU, RAM, GPU, mis à jour chaque seconde.
- Le survol ouvre la carte de détail ; le clic droit permet de quitter.
- On peut changer le bord et déplacer la pastille ; le choix survit au redémarrage.
- Un quatrième indicateur factice (par exemple `disque`, branché en quelques
  minutes) s'affiche sans toucher à l'interface — preuve que l'ajout est simple.
- `cargo build` et `cargo test` passent.

---

## 6. Base de départ : le code source de Codenotch

Oui, on part du portage Windows de Codenotch (`windows/codenotch/` dans
<https://github.com/vinzdg/codenotch>) plutôt que d'une page blanche.

- **Licence MIT** : la réutilisation est permise. On garde le fichier `LICENSE`
  et une mention « basé sur Codenotch de vinzdg » dans le README.
- **On garde** : la fenêtre pilule (fenêtre transparente, sans bordure, toujours
  au premier plan, sans icône dans la barre des tâches), le placement sur les
  quatre bords, le déplacement le long du bord (`carry.rs`), la carte au survol,
  la fenêtre de réglages, l'icône de la zone de notification (`tray.rs`), la
  détection du plein écran (`fullscreen.rs`) et la mémorisation de la configuration.
- **On retire** : tous les fichiers de fournisseurs (`claude_*.rs`, `codex.rs`,
  `cursor.rs`, `grok.rs`, …), les hooks, le serveur d'événements, les alertes de
  session et de réinitialisation, l'affichage dans la barre des tâches
  (`taskbar*.rs`) et tout ce qui ne sert qu'aux assistants IA.
- **On remplace** : le modèle de données des fournisseurs (`usage.rs`,
  `state.rs`) par le contrat d'indicateur et le registre du point 4, la boucle
  de rafraîchissement, et les parties de l'interface qui listent les fournisseurs
  en dur.

**Ordre de travail conseillé**

1. Récupérer le dépôt et compiler la version Windows telle quelle : elle doit
   démarrer avant qu'on y touche.
2. Retirer les fournisseurs et tout ce qui en dépend, jusqu'à obtenir une
   pastille vide qui compile encore.
3. Brancher le registre et les trois indicateurs (CPU, RAM, GPU).
4. Nettoyer la carte de survol et les réglages pour qu'ils ne parlent plus que
   d'indicateurs.
5. Ajouter l'indicateur factice qui prouve qu'un nouvel indicateur s'ajoute
   sans modifier l'interface.

**Mise en garde** : `ui/notch.html` (≈ 187 Ko) et `ui/settings.html`
(≈ 210 Ko) contiennent beaucoup de logique propre aux fournisseurs. Ne pas les
réécrire d'un coup : retirer par morceaux et compiler à chaque étape.

---

## 7. Message à coller dans le mode Code

> Lis `cahier-des-charges.md`. On part du portage Windows de Codenotch
> (<https://github.com/vinzdg/codenotch>, dossier `windows/codenotch`, licence MIT).
> Garde la base visuelle et le comportement de la pastille (fenêtre, placement,
> déplacement le long du bord, carte au survol, réglages), retire les fournisseurs
> d'assistants et tout ce qui n'a plus de sens, puis remplace leur modèle de
> données par le contrat d'indicateur et le registre du point 4. Périmètre de la
> v1 : anneaux CPU, RAM et GPU uniquement, sans droits administrateur. L'interface
> ne doit coder en dur aucun indicateur. Ajoute un indicateur factice dans les
> tests pour prouver qu'un nouvel indicateur s'ajoute sans modifier l'interface.
> Vérifie avec `cargo build` et `cargo test`, puis lance l'application pour me
> montrer le rendu.
