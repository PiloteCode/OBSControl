// Prompts prêts à l'emploi : dans Claude Code, ils apparaissent comme /mcp__obscontrol__<nom>.
use serde_json::{Value, json};

struct PromptArg {
    name: &'static str,
    description: &'static str,
}

struct Prompt {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    argument: PromptArg,
}

const PROMPTS: &[Prompt] = &[
    Prompt {
        name: "go_live",
        title: "Préparer et lancer le direct",
        description: "Vérifie tout avant de lancer le direct sur Twitch et YouTube, puis attend ton feu vert.",
        argument: PromptArg { name: "title", description: "Titre du direct" },
    },
    Prompt {
        name: "diagnostic",
        title: "Diagnostiquer un problème",
        description: "Analyse les performances, les journaux et le réseau pour trouver la cause d'un problème.",
        argument: PromptArg { name: "symptom", description: "Ce que tu constates : saccades, son coupé, images perdues..." },
    },
    Prompt {
        name: "setup_scenes",
        title: "Construire mes scènes de stream",
        description: "Crée les scènes habituelles (le live arrive, jeu, pause, fin du live) à partir de tes fichiers.",
        argument: PromptArg { name: "assetsFolder", description: "Dossier contenant tes visuels et vidéos" },
    },
];

pub fn list() -> Value {
    let prompts: Vec<Value> = PROMPTS
        .iter()
        .map(|prompt| {
            json!({
                "name": prompt.name,
                "title": prompt.title,
                "description": prompt.description,
                "arguments": [{ "name": prompt.argument.name, "description": prompt.argument.description, "required": false }],
            })
        })
        .collect();
    json!({ "prompts": prompts })
}

fn text(prompt: &str, argument: Option<&str>) -> Option<String> {
    let argument = argument.map(str::trim).filter(|value| !value.is_empty());
    Some(match prompt {
        "go_live" => {
            let step = match argument {
                Some(title) => format!(" puis propose de mettre le titre « {title} » sur Twitch et YouTube"),
                None => " : le titre et la catégorie sont-ils à jour ?".into(),
            };
            format!(
                "Prépare mon direct, étape par étape.
1. obs_status : scène en cours, encodeur, performances.
2. multistream_status : chaque destination a-t-elle une clé ? Signale ce qui manque.
3. obs_audio_levels : le micro capte-t-il ? Une source sature-t-elle ?
4. obs_screenshot : montre-moi ce que les spectateurs vont voir et signale tout souci visuel.
5. twitch_channel_get{step}.
Fais-moi un résumé court, avec les points bloquants en premier. Ne lance le direct qu'après ma confirmation explicite."
            )
        }
        "diagnostic" => format!(
            "Diagnostique mon OBS{}.
Consulte obs_status (images perdues au rendu, à l'encodage, sur le réseau), multistream_status (par destination) et obs_logs (filtre sur les erreurs si besoin).
Distingue bien surcharge du rendu, de l'encodeur, et problème réseau. Donne la cause la plus probable, ce qui l'indique dans les données, et la correction à faire. Ne change rien sans me demander.",
            argument.map(|symptom| format!(" : {symptom}")).unwrap_or_default()
        ),
        "setup_scenes" => format!(
            "Aide-moi à construire mes scènes de stream{}.
1. Regarde ce qui existe déjà (obs_scenes avec includeItems) et ne supprime rien.
2. Propose-moi un plan : scènes, sources, ordre, audio. Attends mon accord avant de créer quoi que ce soit.
3. Une fois d'accord, crée tout en consultant obs_describe_properties pour chaque type de source.
4. Vérifie chaque scène avec obs_screenshot et corrige les placements.",
            argument.map(|folder| format!(" avec les fichiers du dossier {folder}")).unwrap_or_default()
        ),
        _ => return None,
    })
}

pub fn get(name: &str, arguments: &Value) -> Option<Value> {
    let prompt = PROMPTS.iter().find(|prompt| prompt.name == name)?;
    let argument = arguments.get(prompt.argument.name).and_then(Value::as_str);
    let body = text(name, argument)?;
    Some(json!({
        "description": prompt.description,
        "messages": [{ "role": "user", "content": { "type": "text", "text": body } }],
    }))
}
