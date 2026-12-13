# OBSControl

Pilote OBS Studio avec Claude, diffuse sur Twitch et YouTube en même temps, et anime ton chat avec un bot.

| Brique | Rôle |
| --- | --- |
| **Plugin natif** (`plugin/`) | Multistream dans OBS, avec encodeur partagé. Ajoute ce que WebSocket ne sait pas faire : schéma de tous les réglages, groupes, interaction avec les sources. |
| **Serveur MCP** (`packages/mcp-server/`) | 69 outils pour Claude : scènes, sources, filtres, audio, captures d'écran, direct, multistream, bot, alertes, widgets, et n'importe quelle requête du protocole. |
| **Application** (`apps/desktop/`) | Direct, multistream, Star tracker, alertes et widgets personnalisés, bot Twitch, chat avec Claude. |
| **Cœur** (`packages/core/`) | Code partagé : connexion à OBS, outils, API Twitch, moteur du bot. |

## Installation

Prérequis : Windows, OBS 31 ou plus récent, Node 22, pnpm, et Visual Studio Build Tools avec les outils C++ (pour compiler le plugin).

```powershell
pnpm install
pnpm build            # plugin natif + serveur MCP + application
node scripts/setup.mjs
```

`setup.mjs` copie le plugin dans `C:\ProgramData\obs-studio\plugins\` et enregistre le serveur MCP dans Claude Code. Il ne touche pas à tes clés.

Puis, dans OBS : **Outils > Paramètres du serveur WebSocket > coche « Activer le serveur WebSocket » > OK**, et redémarre OBS pour charger le plugin. Le mot de passe n'est pas à copier : il est lu dans la configuration d'OBS.

```powershell
pnpm start            # ouvre l'application
```

Options de `setup.mjs` : `--enable-websocket` (active le serveur à ta place, OBS fermé), `--claude-desktop`, `--no-mcp`, `--uninstall`.

Pour un installateur Windows : `pnpm dist` (résultat dans `apps/desktop/release/`).

## Utiliser Claude

Dans Claude Code, demande simplement ce que tu veux :

> Fais un point sur mon OBS.
> Crée une scène « Pause » avec ma vidéo de pause en plein écran et coupe le micro.
> Pourquoi je perds des images ?

Claude voit la sortie d'OBS avec `obs_screenshot` et vérifie ses changements. Trois prompts sont prêts : `/mcp__obscontrol__go_live`, `/mcp__obscontrol__diagnostic`, `/mcp__obscontrol__setup_scenes`.

La page **Claude** de l'application offre le même chat, avec une clé API Anthropic facturée à l'usage. Sans clé, lance `claude` dans ton terminal : les outils sont les mêmes.

## Multistream

Le **stream principal** est celui réglé dans OBS (Paramètres > Stream). Les **destinations** s'ajoutent par-dessus dans l'onglet Multistream, et partent avec lui quand tu lances le direct, même depuis le bouton d'OBS.

Typiquement : Twitch en principal, YouTube en destination.

- **Encodeur partagé** (par défaut) : même flux pour tous, aucune charge en plus.
- **Encodeur dédié** : autre débit ou autre résolution pour une destination, au prix d'un encodage supplémentaire.

Twitch et YouTube demandent une image clé toutes les 2 secondes : réglage dans OBS, Paramètres > Sortie. L'application prévient si ce n'est pas le cas.

Une destination qui tombe ne touche ni le stream principal ni les autres, et se reconnecte seule.

## Bot Twitch

1. Crée une application sur la [console Twitch](https://dev.twitch.tv/console/apps/create) : un nom sans le mot « Twitch », URL de redirection `https://localhost` (la connexion par code ne l'utilise jamais), catégorie **Chat Bot**, type de client **Publique**. Aucun secret n'est nécessaire.
2. Colle son ID client dans l'onglet **Bot Twitch**.
3. Connecte ta chaîne. Un compte séparé pour le bot est facultatif ; donne-lui alors le rôle de modérateur avec `/mod`.

Le bot gère :

- **Commandes** avec variables (`$(user)`, `$(uptime)`, `$(random 1 100)`...), permissions, délais et actions OBS. Tes modérateurs peuvent en créer depuis le chat avec `!addcom`.
- **Commandes intégrées** : `!uptime`, `!followage`, `!title`, `!game`, `!clip`, `!so`, `!marker`, `!scene`, `!permit`, `!ask`...
- **Modération** : liens, mots interdits, majuscules, symboles, répétitions, avec sanctions croissantes.
- **Messages automatiques**, et réactions aux follows, abonnements, bits et raids.
- **Points de chaîne** reliés à des actions OBS.
- **Réponses IA** à `!ask` et aux mentions (clé API requise, facturée à l'usage, plafonnée par heure). Pour de courtes réponses de chat, Claude Haiku coûte bien moins cher que le modèle par défaut : le choix se fait dans l'onglet IA.

## Alertes, Star tracker et widgets

Tout se passe dans la page **Alertes et widgets**. L'application doit rester ouverte (elle se réduit dans la zone de notification).

**Événements** : ajoute en un clic les sources navigateur d'alertes et de chat à tes scènes, avec tes propres vidéos d'alerte pour les follows, abonnements, bits et raids.

**Star tracker** : crée des listes de personnes à repérer. Quand l'une d'elles arrive sur ton stream, l'alerte s'affiche comme pour un follow, avec son avatar, ton titre, ton message, et si tu veux une vidéo et un message dans le chat. Une alerte peut aussi partir sur un **mot-clé** du chat. Le bouton Tester s'affiche à l'écran sans rien écrire dans le chat.

Ce que Twitch permet de voir, et ce qu'il ne permet pas :

- Twitch ne signale pas les arrivées : l'application relève la liste des spectateurs toutes les 30 secondes, et cette liste a elle-même quelques minutes de retard.
- Un spectateur déconnecté de son compte, ou sans le chat ouvert, reste invisible.
- Un message dans le chat prouve la présence : l'alerte part alors tout de suite.
- Lire la liste demande l'autorisation `moderator:read:chatters`. Une chaîne connectée avant l'ajout de cette fonction doit être reconnectée : la page le signale.

**Musiques** : chaque personne d'une liste peut avoir sa propre musique, avec son volume. La musique de la liste sert aux autres, et les follows, abonnements, bits et raids peuvent aussi avoir la leur. En choisissant un fichier, tu sélectionnes le passage à garder, 60 s au plus : l'application en garde sa propre copie, et l'original peut être déplacé ou supprimé. L'alerte reste affichée tant que le passage joue. Formats : mp3, wav, ogg, opus, m4a, aac, flac. Le bouton lecture écoute dans l'application ; Tester, ou un clic sur un avatar, joue dans OBS.

Pour que le son arrive dans le stream, la source d'alertes passe par OBS, avec écoute pour que tu l'entendes aussi : elle apparaît dans le mixeur, où tu règles son volume. Si l'audio du bureau est capturé et actif, ce réglage s'entendrait en double : le son sort alors par Windows, et cette capture l'envoie au stream.

**Widgets** : de petites pages (HTML, CSS, JavaScript) affichées dans OBS, en direct avec le bot. Pars d'un modèle (stars présentes, dernier événement, compteur de follows) ou demande à Claude de les écrire. Le code reçoit les événements avec `OBSControl.on('alert' | 'chat' | 'presence', fonction)` ; passe le texte des spectateurs dans `OBSControl.esc(texte)` avant de l'insérer dans la page.

Si le port du serveur local change, les sources `OBSControl - ...` sont rebranchées à la connexion à OBS. Les autres sources ne sont jamais modifiées.

## YouTube (facultatif)

Le multistream n'a besoin que de la clé de stream. Pour changer le titre et la description du direct depuis l'application ou via Claude, il faut un identifiant OAuth « Application de bureau » sur la [console Google Cloud](https://console.cloud.google.com/apis/credentials), avec l'API YouTube Data v3 activée. Renseigne-le dans les Réglages.

## Sécurité

- **Clés de stream** : chiffrées au repos avec DPAPI, jamais renvoyées par le plugin, jamais acceptées en paramètre d'un outil. Claude ne les voit pas : les réponses sont filtrées, et réécrire une valeur masquée conserve la vraie clé.
- **Spectateurs** : le chat est traité comme une donnée. Les réponses IA du bot n'ont **aucun outil** : un message malveillant ne peut produire qu'une phrase dans le chat, qui repasse par les filtres (liens retirés, mots interdits, pas de commandes). Les actions OBS accessibles depuis le chat forment une liste fermée, avec permissions.
- **Actions sensibles** (lancer le direct, écrire dans le chat, supprimer...) : dans le chat de l'application, elles attendent ta validation, sauf si tu choisis de t'en passer. Dans Claude Code, ce sont ses propres permissions qui s'appliquent.
- **API locale** : uniquement sur `127.0.0.1`, jeton obligatoire, protégée contre le DNS rebinding. Le serveur MCP n'y accède ni aux réglages ni aux secrets.
- **Secrets de l'application** (clé API, comptes) : chiffrés par Windows via `safeStorage`.

## Limites connues

- **Transitions** : ni le protocole ni l'API des plugins ne permettent d'en ajouter à la liste d'OBS. Ajoute par exemple ton Stinger à la main (dock Transitions de scène, +), Claude peut ensuite le configurer.
- **Fermeture brutale d'OBS** (`taskkill` avec la fenêtre masquée) : OBS plante sur cette voie, même sans ce plugin (`baseline-no-plugin.mjs`). La fermeture normale est propre.
- **Windows uniquement** pour le plugin : chiffrement DPAPI et lancement de l'application.
- **Plugin compilé pour une version d'OBS** : après une mise à jour majeure d'OBS, relance `pnpm build:plugin` puis `node scripts/setup.mjs`.
- **YouTube Live Chat** : le bot ne lit que le chat Twitch.

## Développement

```powershell
pnpm dev              # application avec rechargement à chaud
pnpm test             # tests unitaires (faux serveurs Twitch et Claude)
pnpm typecheck
```

L'interface reprend la pile de PiloteHeberg, sans Next (une application Electron n'a pas de serveur) : React et Vite, Tailwind 4, composants shadcn sur Radix, cmdk, sonner, TanStack Query, GSAP avec MorphSVG, Geist et lucide. Le système visuel est volontairement sombre, plat et dense : ni dégradé, ni ombre décorative. L'orange de la chaîne est réservé à la marque et au bouton de lancement du direct.

Les tests d'intégration tournent sur une **copie isolée d'OBS** : sa propre configuration, son propre port, de vraies diffusions vers des serveurs RTMP locaux. Ton installation réelle n'est jamais touchée.

```powershell
$env:OBSCONTROL_SANDBOX_DIR = "$env:TEMP\obs-sandbox"
node scripts/dev/obs-sandbox.mjs setup
node scripts/dev/obs-sandbox.mjs start
node packages/core/test/integration/plugin-smoke.mjs      # multistream de bout en bout
node packages/core/test/integration/plugin-network.mjs    # coupures réseau réelles
node packages/core/test/integration/plugin-restart.mjs    # redémarrage, fermeture en plein direct
node packages/mcp-server/test/integration/mcp-e2e.mjs     # vrai client MCP
node scripts/dev/drive-app.mjs tour                       # pilote l'application et prend des captures
```

Scénarios de `drive-app.mjs` : `tour` (toutes les pages et un direct complet), `splash`, `reduced-motion`, `no-obs`, `stars` (Star tracker et widgets face à un faux Twitch, jusqu'à la sortie d'OBS), `reopen` (à lancer après `stars`), `sound` (les musiques jusque dans le flux reçu, sans aucun son sur la machine), `trim` (choix du passage, sans OBS), `chat` (page Claude face à une fausse API), `overlay`, `repair`, `packaged`.

Ces tests s'attendent à trouver `ffmpeg` et `ffprobe` dans le PATH.

La documentation du protocole se régénère avec `node scripts/dev/update-protocol.mjs <protocol.json>`.

## Licence

GPL-2.0-or-later : le plugin s'appuie sur libobs, sous cette licence. Voir [LICENSE](LICENSE).

L'application embarque GSAP, soumis à sa propre licence gratuite : [gsap.com/standard-license](https://gsap.com/standard-license).
