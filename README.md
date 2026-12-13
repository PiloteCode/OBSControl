<p align="center">
  <img src="docs/banner.svg" alt="OBSControl : pilote OBS Studio avec Claude, en natif." width="100%">
</p>

<p align="center">
  <b>Ton OBS, piloté par Claude.</b><br>
  Scènes, sources, multistream, alertes et bot Twitch dans une seule application native et légère,<br>
  qui démarre avec OBS sans jamais passer devant lui.
</p>

<p align="center">
  <img src="docs/specs.svg" alt="Chiffres clés d'OBSControl" width="100%">
</p>

<p align="center">
  <img src="docs/screenshots/direct.png" alt="La page Direct : chrono, lancement du direct, destinations, scènes, performances et stars présentes" width="100%">
</p>

<br>

## Ce que tu as sous la main

### `01` &nbsp;Direct

Le chrono du live, **Lancer le direct** et **Enregistrer**, l'état de chaque destination, tes scènes en un clic, les performances d'OBS (processeur, images par seconde, mémoire, images perdues au rendu, à l'encodage et sur le réseau) et le mixeur audio. Les stars de tes listes présentes sur le stream s'affichent à côté. <kbd>Ctrl</kbd> <kbd>K</kbd> ouvre la recherche : une page ou une scène en quelques lettres.

### `02` &nbsp;Claude

Claude voit la sortie d'OBS et règle tout : scènes, sources, filtres, audio, multistream, bot, widgets. Chaque action s'affiche dans la conversation, avec la capture d'écran quand il vérifie son travail. Tu valides ses actions une par une, ou tu le laisses faire.

<p align="center">
  <img src="docs/screenshots/claude.png" alt="Claude crée une scène de pause dans OBS et vérifie le rendu par une capture" width="100%">
</p>

### `03` &nbsp;Alertes et widgets

- **Star tracker** : des listes de personnes (amis, modos, créateurs invités). Dès que l'une d'elles arrive sur le stream ou écrit dans le chat, son alerte part dans OBS. Une règle peut aussi réagir à des mots-clés du chat.
- **Événements** : follow, abonnement, réabonnement, abonnements offerts, bits et raid. Chaque réaction a son texte, son média et sa musique, avec un découpage du passage à jouer, et la dédicace automatique lors d'un raid. Les overlays d'alertes et de chat s'ajoutent à une scène en un clic.
- **Widgets** : du HTML, du CSS et du JavaScript branchés sur les événements du stream, à partir de modèles ou écrits par Claude. L'aperçu montre ce qu'OBS affiche vraiment.

<p align="center">
  <img src="docs/screenshots/star-tracker.png" alt="Star tracker : listes surveillées, aperçu d'une alerte et spectateurs présents" width="49%">
  <img src="docs/screenshots/widgets.png" alt="Éditeur de widgets avec aperçu" width="49%">
</p>

### `04` &nbsp;Bot Twitch

Le chat en direct, des commandes personnalisées et intégrées (`!uptime`, `!followage`, `!title`, `!game`, `!clip`, `!so`, `!ask`…), des messages automatiques, une modération réglable (liens, mots interdits, majuscules, symboles, répétitions, sanctions croissantes) et des réponses de Claude dans le chat.

<p align="center">
  <img src="docs/screenshots/bot-chat.png" alt="Le chat Twitch en direct dans le bot" width="49%">
  <img src="docs/screenshots/moderation.png" alt="Les réglages de modération du bot" width="49%">
</p>

### `05` &nbsp;Multistream

Un seul direct sur toutes tes plateformes, grâce au plugin natif : encodeur partagé ou séparé, chaque destination suit le direct principal ou démarre seule, et la clé YouTube se récupère en un clic.

<p align="center">
  <img src="docs/screenshots/multistream.png" alt="Les destinations du multistream" width="100%">
</p>

### `06` &nbsp;Réglages

L'installation se vérifie toute seule (OBS, plugin, serveur WebSocket, Claude Code, Claude Desktop), avec la correction à un clic. La clé API et les comptes sont chiffrés par Windows.

<br>

## Discrète au démarrage

Quand OBS démarre, OBSControl démarre avec lui, mais reste dans la zone de notification : **aucune fenêtre ne passe devant OBS**. Un clic sur l'icône, ou un second lancement, ouvre la fenêtre. La fermer la renvoie dans la zone de notification, où les alertes, le bot et le multistream continuent de tourner. **Quitter** l'arrête pour de bon.

Ouverte à la main, l'application joue son écran de chargement : le logo se transforme, rejoint sa place dans la barre latérale et l'interface se dévoile autour de lui.

<p align="center">
  <img src="docs/splash.gif" alt="L'écran de chargement : le logo se transforme, s'envole vers la barre latérale et l'interface se dévoile" width="100%">
</p>

<br>

## Claude Code et Claude Desktop

`obscontrol-mcp.exe` est un serveur MCP qui donne à Claude **69 outils**, sans passer par l'application pour tout ce qui touche OBS :

| Domaine | Outils |
| --- | --- |
| Situation | `obs_status` `obs_capabilities` `obs_screenshot` `obs_logs` `obs_events` `obs_video_settings` `obs_profiles` |
| Scènes | `obs_scenes` `obs_scene_switch` `obs_scene_create` `obs_scene_rename` `obs_scene_remove` `obs_studio_mode` `obs_transitions` `obs_transition_set` `obs_transition_trigger` |
| Éléments et sources | `obs_items` `obs_item_add` `obs_item_update` `obs_item_remove` `obs_item_advanced` `obs_group` `obs_inputs` `obs_input_create` `obs_input_get` `obs_input_update` `obs_input_remove` `obs_input_press_button` `obs_text_set` `obs_source_interact` `obs_open_dialog` `obs_describe_properties` |
| Filtres et audio | `obs_filters` `obs_filter_add` `obs_filter_update` `obs_filter_remove` `obs_audio_mixer` `obs_audio_set` `obs_audio_levels` `obs_media` |
| Sorties | `obs_stream_start` `obs_stream_stop` `obs_stream_service` `obs_record` `obs_replay_buffer` `obs_virtual_cam` `obs_hotkeys` |
| Multistream | `multistream_status` `multistream_destination_add` `multistream_destination_update` `multistream_destination_remove` `multistream_toggle` |
| Twitch et YouTube | `twitch_channel_get` `twitch_channel_update` `twitch_action` `youtube_broadcast_get` `youtube_broadcast_update` |
| Bot | `bot_status` `bot_say` `bot_commands` `bot_command_set` `bot_command_remove` `bot_timers` `bot_alert_rules` `bot_widgets` `bot_settings` |
| Tout le reste | `obs_protocol_search` `obs_request` `obs_batch` : n'importe quelle requête du protocole obs-websocket 5 |

Trois invites sont prêtes : `go_live` (vérifications avant le direct), `diagnostic` et `setup_scenes`. Les consignes du serveur demandent à Claude de ne lancer le direct, d'écrire dans le chat ou de changer le titre que sur ta demande, et les clés de stream sont masquées dans tout ce qu'il lit.

L'installation enregistre le serveur dans Claude Code pour tous tes projets ; pour Claude Desktop, c'est un bouton dans les réglages.

<br>

## Installation

Il te faut Windows 10 ou 11, [OBS Studio](https://obsproject.com) 31 ou plus récent, et [Rust](https://rustup.rs). Pour compiler le plugin : [Node 22](https://nodejs.org) et les outils C++ de Visual Studio.

Ferme OBS, puis :

```powershell
git clone https://github.com/PiloteCode/OBSControl
cd OBSControl
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

Le script compile ce qui manque, puis :

1. remplace l'ancienne version Electron si elle est installée, en gardant tes réglages, tes comptes et tes médias ;
2. installe l'application dans `%LOCALAPPDATA%\Programs\OBSControl`, avec son raccourci dans le menu Démarrer ;
3. installe le plugin natif dans OBS ;
4. enregistre le serveur MCP dans Claude Code ;
5. ouvre OBSControl.

Dans OBS, active le serveur WebSocket une fois pour toutes : **Outils > Paramètres du serveur WebSocket > Activer le serveur WebSocket**. Le mot de passe se lit tout seul dans la configuration d'OBS.

Pour désinstaller : **Paramètres Windows > Applications > OBSControl**, ou `scripts\install.ps1 -Uninstall`. Tes réglages restent dans `%APPDATA%\OBSControl`.

<br>

## Sous le capot

Tout est en Rust, sauf le plugin OBS, en C++. L'interface est dessinée par le GPU avec [Slint](https://slint.dev) : pas de navigateur embarqué, pas de pages web. Les animations sont décrites dans l'interface elle-même et suivent le réglage « Effets d'animation » de Windows.

| Brique | Rôle |
| --- | --- |
| [`crates/app`](crates/app) | L'application : interface Slint, zone de notification, serveur local des overlays, lecture et découpage des médias, chat avec Claude |
| [`crates/obs`](crates/obs) | Client obs-websocket 5 : authentification, reconnexion, événements, documentation embarquée du protocole |
| [`crates/tools`](crates/tools) | Les 69 outils, partagés par le serveur MCP et le chat de l'application |
| [`crates/mcp`](crates/mcp) | Le serveur MCP, sur l'entrée et la sortie standard |
| [`crates/twitch`](crates/twitch) | Connexion par code (device flow), API Helix et EventSub |
| [`crates/bot`](crates/bot) | Le moteur du bot : commandes, messages automatiques, modération, alertes, Star tracker, widgets |
| [`plugin`](plugin) | Le plugin OBS : multistream avec encodeur partagé, schéma de tous les réglages, groupes, interaction avec les sources, lancement discret de l'application |

Les secrets (clé API, jetons Twitch et YouTube) sont chiffrés avec DPAPI, liés à ta session Windows. Le serveur local des overlays n'écoute que sur `127.0.0.1`, vérifie l'en-tête `Host` de chaque requête et protège son API par un jeton.

<br>

## Développement

```powershell
cargo test --workspace                          # tests unitaires et de bout en bout hors ligne
cargo build --release -p obscontrol -p obscontrol-mcp
node plugin/build.mjs                           # le plugin, dans plugin/dist
```

Pour tester sans toucher à ta vraie configuration, `scripts/dev/obs-sandbox.mjs` prépare une copie portable d'OBS, avec ses propres réglages et son propre port. L'application et le serveur MCP s'y branchent avec `OBS_WS_URL` et `OBS_WS_PASSWORD`, et `OBSCONTROL_DATA_DIR` leur donne un dossier de données à part. `OBSCONTROL_E2E_TOUR` fait parcourir toutes les pages à l'application et en prend des captures : celles de ce README en viennent.

<br>

## Licence

L'application et ses crates sont sous [GPL 3.0 ou ultérieure](LICENSE), le plugin OBS sous [GPL 2.0 ou ultérieure](plugin/LICENSE), comme OBS. Polices [Geist](https://vercel.com/font) (SIL Open Font License), icônes [Lucide](https://lucide.dev) (ISC).

<p align="center"><sub>Fait par <a href="https://github.com/PiloteCode">Pilote Production</a> · Interface <a href="https://slint.dev">Made with Slint</a></sub></p>
