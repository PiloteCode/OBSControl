// Musiques des alertes : décodage, forme d'onde, passage choisi écrit en WAV, et copies gardées par l'application.
// Supprimer ou déplacer le fichier d'origine ne casse donc aucune alerte.
use std::path::{Path, PathBuf};

use serde_json::Value;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::common::Tier;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use unicode_normalization_lite::strip_accents;

pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;
pub const AUDIO_EXTENSIONS: &[&str] = &["mp3", "wav", "ogg", "opus", "m4a", "aac", "flac"];
pub const MIN_CLIP_SEC: f64 = 0.5;
pub const MAX_CLIP_SEC: f64 = 60.0;
pub const DEFAULT_CLIP_SEC: f64 = 20.0;
/// Fondus aux bords du passage, pour éviter un claquement à la coupe.
pub const FADE_IN_SEC: f64 = 0.03;

pub fn fade_out_seconds(length: f64) -> f64 {
    (length / 3.0).min(0.5)
}

/// Audio décodé : échantillons entrelacés en f32.
#[derive(Clone)]
pub struct Decoded {
    pub samples: Vec<f32>,
    pub channels: u16,
    pub rate: u32,
}

impl Decoded {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }

    pub fn duration(&self) -> f64 {
        self.frames() as f64 / self.rate.max(1) as f64
    }

    /// Niveau maximal de chaque tranche, de 0 à 1, pour dessiner la forme d'onde.
    pub fn peaks(&self, bars: usize) -> Vec<f32> {
        let channels = self.channels.max(1) as usize;
        let frames = self.frames();
        let size = (frames / bars).max(1);
        (0..bars)
            .map(|bar| {
                let from = bar * size;
                let to = frames.min(from + size);
                let mut max = 0f32;
                // Une trame sur quatre suffit pour l'affichage.
                let mut frame = from;
                while frame < to {
                    for channel in 0..channels {
                        max = max.max(self.samples[frame * channels + channel].abs());
                    }
                    frame += 4;
                }
                max.min(1.0)
            })
            .collect()
    }

    /// Passage choisi, avec un fondu bref au début et plus long à la fin (au plus deux canaux).
    pub fn clip(&self, start: f64, end: f64) -> Decoded {
        let channels = self.channels.max(1) as usize;
        let out_channels = channels.min(2);
        let rate = self.rate as f64;
        let first = ((start * rate).floor().max(0.0) as usize).min(self.frames());
        let last = ((end * rate).floor() as usize).min(self.frames());
        let frames = last.saturating_sub(first);
        let fade_in = ((FADE_IN_SEC * rate).floor() as usize).max(1);
        let fade_out = ((fade_out_seconds(frames as f64 / rate) * rate).floor() as usize).max(1);
        let mut samples = Vec::with_capacity(frames * out_channels);
        for frame in 0..frames {
            let remaining = frames - 1 - frame;
            let gain = (frame as f32 / fade_in as f32).min(remaining as f32 / fade_out as f32).min(1.0);
            for channel in 0..out_channels {
                let value = self.samples[(first + frame) * channels + channel] * gain;
                samples.push(value.clamp(-1.0, 1.0));
            }
        }
        Decoded { samples, channels: out_channels as u16, rate: self.rate }
    }

    /// WAV 16 bits.
    pub fn to_wav(&self) -> Vec<u8> {
        let channels = self.channels.max(1);
        let data_bytes = (self.samples.len() * 2) as u32;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&(self.rate * channels as u32 * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for sample in &self.samples {
            let value = if *sample < 0.0 { (sample * 32768.0) as i16 } else { (sample * 32767.0) as i16 };
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }
}

fn codecs() -> &'static CodecRegistry {
    static REGISTRY: std::sync::OnceLock<CodecRegistry> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        // Décodeur Opus en Rust pur : un décodeur officiel le remplacera s'il arrive.
        registry.register_audio_decoder_at_tier::<symphonia_opus::OpusDecoder>(Tier::Fallback);
        registry
    })
}

pub fn check_audio_file(path: &Path) -> anyhow::Result<()> {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    if !AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        anyhow::bail!("Format de fichier non pris en charge.");
    }
    let metadata = std::fs::metadata(path).map_err(|_| anyhow::anyhow!("Fichier introuvable : {}", path.display()))?;
    if metadata.len() > MAX_FILE_BYTES {
        anyhow::bail!("Fichier trop lourd : 100 Mo au plus.");
    }
    Ok(())
}

/// Décode tout le fichier. À appeler hors du fil de l'interface.
pub fn decode_file(path: &Path) -> anyhow::Result<Decoded> {
    check_audio_file(path)?;
    let file = std::fs::File::open(path)?;
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, source, FormatOptions::default(), MetadataOptions::default())
        .map_err(|_| anyhow::anyhow!("Ce fichier ne peut pas être lu."))?;
    let track = format.default_track(TrackType::Audio).ok_or_else(|| anyhow::anyhow!("Aucune piste audio dans ce fichier."))?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| anyhow::anyhow!("Ce fichier ne peut pas être lu."))?;
    let mut decoder = codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|_| anyhow::anyhow!("Format audio non pris en charge."))?;
    let track_id = track.id;

    let mut samples: Vec<f32> = Vec::new();
    let mut chunk: Vec<f32> = Vec::new();
    let mut channels = 0u16;
    let mut rate = 0u32;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => break,
            Err(SymphoniaError::IoError(_)) => break,
            Err(_) => break,
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buffer) => {
                if rate == 0 {
                    rate = buffer.spec().rate();
                    channels = buffer.spec().channels().count() as u16;
                }
                chunk.resize(buffer.samples_interleaved(), 0.0);
                buffer.copy_to_slice_interleaved(&mut chunk);
                samples.extend_from_slice(&chunk);
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        }
        // Garde-fou : 15 minutes de son au plus.
        if rate > 0 && samples.len() > rate as usize * channels.max(1) as usize * 900 {
            break;
        }
    }
    if samples.is_empty() || rate == 0 || channels == 0 {
        anyhow::bail!("Ce fichier ne peut pas être lu.");
    }
    Ok(Decoded { samples, channels, rate })
}

/// Nom de fichier lisible et sans risque, tiré du nom d'origine.
pub fn slug(name: &str) -> String {
    let plain = strip_accents(name).to_lowercase();
    let mut out = String::new();
    let mut dash = false;
    for c in plain.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let trimmed: String = out.trim_matches('-').chars().take(40).collect();
    let trimmed = trimmed.trim_end_matches('-').to_string();
    if trimmed.is_empty() { "musique".into() } else { trimmed }
}

fn short_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

/// Nom de fichier sans dossier, sans l'identifiant ajouté par la bibliothèque.
pub fn display_name(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_string();
    let re = regex::Regex::new(r"(?i)-[0-9a-f]{8}(\.\w+)$").expect("regex valide");
    re.replace(&name, "$1").into_owned()
}

pub struct MediaLibrary {
    pub dir: PathBuf,
}

impl MediaLibrary {
    pub fn new(dir: PathBuf) -> Self {
        MediaLibrary { dir }
    }

    fn normalized(path: &Path) -> String {
        std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().to_lowercase()
    }

    /// Vrai si le fichier est une copie gardée par l'application.
    pub fn contains(&self, path: &Path) -> bool {
        let dir = Self::normalized(&self.dir);
        Self::normalized(path).starts_with(&format!("{dir}{}", std::path::MAIN_SEPARATOR))
    }

    /// Enregistre un passage coupé, au format WAV. Rend le chemin de la copie.
    pub fn save_clip(&self, clip: &Decoded, source_name: &str) -> anyhow::Result<String> {
        let bytes = clip.to_wav();
        if bytes.len() as u64 > MAX_FILE_BYTES {
            anyhow::bail!("Passage trop lourd.");
        }
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(format!("{}-{}.wav", slug(source_name), short_id()));
        std::fs::write(&path, bytes)?;
        Ok(path.to_string_lossy().into_owned())
    }

    /// Une musique choisie hors de l'application (par Claude, ou avant cette fonction) est copiée ici.
    pub fn adopt(&self, path: &str) -> anyhow::Result<String> {
        let source = Path::new(path);
        if path.is_empty() || self.contains(source) {
            return Ok(path.to_string());
        }
        let name = source.file_name().and_then(|n| n.to_str()).unwrap_or(path).to_string();
        let extension = source.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
        if !AUDIO_EXTENSIONS.contains(&extension.as_str()) {
            anyhow::bail!("Format de musique non pris en charge : {name}");
        }
        let metadata = std::fs::metadata(source).map_err(|_| anyhow::anyhow!("Musique introuvable : {path}"))?;
        if metadata.len() > MAX_FILE_BYTES {
            anyhow::bail!("Musique trop lourde, 100 Mo au plus : {name}");
        }
        std::fs::create_dir_all(&self.dir)?;
        let stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or("musique");
        let copy = self.dir.join(format!("{}-{}.{extension}", slug(stem), short_id()));
        std::fs::copy(source, &copy)?;
        Ok(copy.to_string_lossy().into_owned())
    }

    /// Adopte les musiques d'une règle reçue (objet JSON partiel).
    pub fn adopt_rule(&self, rule: &mut Value) -> anyhow::Result<()> {
        if let Some(path) = rule.get("soundPath").and_then(Value::as_str).map(String::from) {
            rule["soundPath"] = Value::String(self.adopt(&path)?);
        }
        if let Some(sounds) = rule.get_mut("personalSounds").and_then(Value::as_object_mut) {
            for sound in sounds.values_mut() {
                if let Some(path) = sound.get("path").and_then(Value::as_str).map(String::from) {
                    sound["path"] = Value::String(self.adopt(&path)?);
                }
            }
        }
        Ok(())
    }

    /// Supprime les copies que plus rien n'utilise. Ne touche jamais à un fichier hors de la bibliothèque.
    pub fn prune(&self, used: &[String]) -> Vec<String> {
        let keep: Vec<String> = used.iter().filter(|p| !p.is_empty()).map(|p| Self::normalized(Path::new(p))).collect();
        let mut removed = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return removed };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || keep.contains(&Self::normalized(&path)) {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                removed.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        removed
    }
}

/// Toutes les musiques utilisées par les réglages du bot (JSON).
pub fn sounds_in_use(settings: &Value) -> Vec<String> {
    let mut paths = Vec::new();
    for rule in settings["alertRules"].as_array().into_iter().flatten() {
        if let Some(path) = rule["soundPath"].as_str() {
            paths.push(path.to_string());
        }
        for sound in rule["personalSounds"].as_object().into_iter().flat_map(|m| m.values()) {
            if let Some(path) = sound["path"].as_str() {
                paths.push(path.to_string());
            }
        }
    }
    for media in settings["alerts"].as_object().into_iter().flat_map(|m| m.values()) {
        if let Some(path) = media["soundPath"].as_str() {
            paths.push(path.to_string());
        }
    }
    paths
}

/// Garde le passage dans le fichier, entre la durée minimale et la durée maximale.
pub fn fit_range(start: f64, end: f64, moving_start: bool, duration: f64) -> (f64, f64) {
    let min_length = MIN_CLIP_SEC.min(duration);
    let mut from = start.clamp(0.0, duration);
    let mut to = end.clamp(0.0, duration);
    if moving_start {
        from = from.max(to - MAX_CLIP_SEC).max(0.0).min((to - min_length).max(0.0));
    } else {
        to = to.min(from + MAX_CLIP_SEC).min(duration).max((from + min_length).min(duration));
    }
    (from, to)
}

mod unicode_normalization_lite {
    /// Retire les accents courants (é -> e) pour fabriquer un nom de fichier.
    pub fn strip_accents(text: &str) -> String {
        text.chars()
            .map(|c| match c {
                'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => 'a',
                'À' | 'Â' | 'Ä' | 'Á' | 'Ã' | 'Å' => 'A',
                'é' | 'è' | 'ê' | 'ë' => 'e',
                'É' | 'È' | 'Ê' | 'Ë' => 'E',
                'î' | 'ï' | 'í' | 'ì' => 'i',
                'Î' | 'Ï' | 'Í' | 'Ì' => 'I',
                'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o',
                'Ô' | 'Ö' | 'Ó' | 'Ò' | 'Õ' => 'O',
                'ù' | 'û' | 'ü' | 'ú' => 'u',
                'Ù' | 'Û' | 'Ü' | 'Ú' => 'U',
                'ç' => 'c',
                'Ç' => 'C',
                'ñ' => 'n',
                'Ñ' => 'N',
                'ÿ' => 'y',
                other => other,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(seconds: f64) -> Decoded {
        let rate = 48_000u32;
        let frames = (seconds * rate as f64) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let value = (frame as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5;
            samples.push(value);
            samples.push(value);
        }
        Decoded { samples, channels: 2, rate }
    }

    #[test]
    fn ecrit_un_passage_en_wav_avec_fondus() {
        let audio = sine(3.0);
        let clip = audio.clip(1.0, 2.0);
        assert_eq!(clip.frames(), 48_000);
        assert_eq!(clip.samples[0], 0.0);
        assert!(clip.samples[clip.samples.len() - 1].abs() < 0.001);
        let wav = clip.to_wav();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 48_000 * 2 * 2);
    }

    #[test]
    fn relit_le_wav_ecrit() {
        let dir = std::env::temp_dir().join(format!("obscontrol-media-{}", std::process::id()));
        let library = MediaLibrary::new(dir.clone());
        let stored = library.save_clip(&sine(1.0).clip(0.0, 1.0), "Ma Musique d'été").unwrap();
        assert!(stored.contains("ma-musique-d-ete-"));
        let decoded = decode_file(Path::new(&stored)).unwrap();
        assert_eq!(decoded.rate, 48_000);
        assert!((decoded.duration() - 1.0).abs() < 0.01);
        assert_eq!(library.prune(&[stored.clone()]).len(), 0);
        assert_eq!(library.prune(&[]).len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn borne_le_passage() {
        assert_eq!(fit_range(0.0, 90.0, false, 120.0), (0.0, 60.0));
        assert_eq!(fit_range(50.0, 50.1, true, 120.0), (49.6, 50.1));
        assert_eq!(display_name("C:\\media\\ma-musique-1a2b3c4d.wav"), "ma-musique.wav");
    }
}
