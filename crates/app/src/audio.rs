// Écoute dans l'application : une seule musique à la fois, sur la sortie audio par défaut.
// Le son des alertes, lui, part dans OBS : cette écoute ne sert qu'à choisir et vérifier.
use std::sync::mpsc;
use std::time::Duration;

use crate::media::Decoded;

enum Command {
    Play { audio: Decoded, volume: f32, tag: String },
    SetVolume { tag: String, volume: f32 },
    Stop,
}

/// État de la lecture, relevé par l'interface.
#[derive(Clone, Default)]
pub struct PlaybackState {
    pub tag: Option<String>,
}

#[derive(Clone)]
pub struct AudioPlayer {
    commands: mpsc::Sender<Command>,
    state: std::sync::Arc<std::sync::Mutex<PlaybackState>>,
}

impl AudioPlayer {
    pub fn new() -> Self {
        let (commands, receiver) = mpsc::channel::<Command>();
        let state = std::sync::Arc::new(std::sync::Mutex::new(PlaybackState::default()));
        let shared = state.clone();
        // La sortie audio vit sur son propre fil : elle n'est ouverte qu'à la première écoute.
        std::thread::Builder::new()
            .name("obscontrol-audio".into())
            .spawn(move || {
                let mut output: Option<rodio::OutputStream> = None;
                let mut sink: Option<rodio::Sink> = None;
                let mut current: Option<String> = None;
                loop {
                    let command = match receiver.recv_timeout(Duration::from_millis(200)) {
                        Ok(command) => Some(command),
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    match command {
                        Some(Command::Play { audio, volume, tag }) => {
                            if let Some(old) = sink.take() {
                                old.stop();
                            }
                            if output.is_none() {
                                output = rodio::OutputStreamBuilder::open_default_stream().ok().map(|mut stream| {
                                    stream.log_on_drop(false);
                                    stream
                                });
                            }
                            let Some(stream) = output.as_ref() else {
                                *shared.lock().unwrap() = PlaybackState::default();
                                continue;
                            };
                            let new_sink = rodio::Sink::connect_new(stream.mixer());
                            new_sink.set_volume(volume);
                            new_sink.append(rodio::buffer::SamplesBuffer::new(audio.channels, audio.rate, audio.samples));
                            sink = Some(new_sink);
                            current = Some(tag.clone());
                            *shared.lock().unwrap() = PlaybackState { tag: Some(tag) };
                        }
                        Some(Command::SetVolume { tag, volume }) => {
                            if current.as_deref() == Some(tag.as_str()) {
                                if let Some(sink) = sink.as_ref() {
                                    sink.set_volume(volume);
                                }
                            }
                        }
                        Some(Command::Stop) => {
                            if let Some(old) = sink.take() {
                                old.stop();
                            }
                            current = None;
                            *shared.lock().unwrap() = PlaybackState::default();
                        }
                        None => {}
                    }
                    // Fin naturelle de la lecture.
                    if sink.as_ref().is_some_and(|s| s.empty()) {
                        sink = None;
                        current = None;
                        *shared.lock().unwrap() = PlaybackState::default();
                    }
                }
            })
            .expect("fil audio");
        AudioPlayer { commands, state }
    }

    pub fn play(&self, audio: Decoded, volume_percent: f32, tag: &str) {
        let _ = self.commands.send(Command::Play { audio, volume: (volume_percent / 100.0).clamp(0.0, 1.0), tag: tag.to_string() });
    }

    pub fn set_volume(&self, tag: &str, volume_percent: f32) {
        let _ = self.commands.send(Command::SetVolume { tag: tag.to_string(), volume: (volume_percent / 100.0).clamp(0.0, 1.0) });
    }

    pub fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
    }

    pub fn state(&self) -> PlaybackState {
        self.state.lock().unwrap().clone()
    }
}
