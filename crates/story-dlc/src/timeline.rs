//! Events run before a dialogue page. The asset IDs belong only to this overlay.
use super::*;

#[derive(Serialize, Deserialize)]
pub(super) struct Event {
    pub at: usize,
    #[serde(flatten)]
    pub action: Cue,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Cue {
    Back {
        id: u32,
        file: String,
    },
    Show {
        id: u32,
        file: String,
        position: Position,
    },
    Hide {
        position: Position,
    },
    Speaker {
        name: String,
    },
    NativeBgm {
        cue: String,
    },
    NativeSe {
        cue: String,
    },
    StopNativeBgm {
        cue: String,
    },
    StopNativeSe {
        cue: String,
    },
    StopBgm {
        cue: String,
    },
    Voice {
        bank: u32,
        cue: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_gain: Option<f32>,
    },
    Sound {
        kind: Sound,
        cue: String,
        file: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_gain: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        loop_start: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        loop_end: Option<u32>,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Sound {
    Bgm,
    Se,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Position {
    Left,
    Center,
    Right,
}
impl Position {
    fn slot(&self) -> (&'static str, u8) {
        match self {
            Self::Left => ("A", 0),
            Self::Center => ("B", 1),
            Self::Right => ("C", 2),
        }
    }
}
fn valid_bgm(cue: &str) -> bool {
    cue.strip_prefix("BGM_EVENT_").is_some_and(|n| {
        n.strip_prefix('9').is_some_and(|digits| {
            (2..=4).contains(&digits.len()) && digits.bytes().all(|c| c.is_ascii_digit())
        }) || (n.len() == 3
            && n.as_bytes()[0].is_ascii_uppercase()
            && n.as_bytes()[1..].iter().all(u8::is_ascii_alphanumeric))
    })
}
fn valid_se(cue: &str) -> bool {
    cue.split_once('_').is_some_and(|(stem, name)| {
        name.len() == 10
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
            && (stem.len() == 2
                && (stem.starts_with('9') || stem.as_bytes()[0].is_ascii_uppercase())
                && stem.as_bytes()[1].is_ascii_alphanumeric()
                || stem.strip_prefix('9').is_some_and(|digits| {
                    (1..=4).contains(&digits.len()) && digits.bytes().all(|c| c.is_ascii_digit())
                }))
    })
}
fn valid_voice(cue: &str) -> bool {
    ["0_B", "0_V"].into_iter().any(|prefix| {
        cue.strip_prefix(prefix)
            .is_some_and(|n| (3..=5).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit()))
    })
}

// Resident cues never allocate an overlay slot. Only se has no fade argument.
fn resident(command: &str, cue: &str) -> Result<String> {
    ensure!(key(cue), "invalid native audio cue");
    let fade = if command == "se" { "" } else { " 0.1" };
    Ok(format!("[{command} {cue}{fade}]"))
}

impl Cue {
    pub fn audio(&self) -> Option<String> {
        match self {
            Self::Sound {
                kind: Sound::Bgm,
                cue,
                ..
            } => Some(format!("Audio/Bgm/{cue}.cpk.bytes")),
            Self::Sound {
                kind: Sound::Se,
                cue,
                ..
            } => Some(format!("Audio/SE_{}.cpk.bytes", cue.split('_').next()?)),
            Self::Voice { bank, cue, .. } => Some(format!(
                "Audio/{}_{bank}.cpk.bytes",
                if cue.starts_with("0_B") {
                    "Servants"
                } else {
                    "ValVoice"
                }
            )),
            _ => None,
        }
    }
    pub fn image(&self) -> Option<(String, &str)> {
        match self {
            Self::Back { id, file } => Some((format!("Back/back{id}"), file)),
            Self::Show { id, file, .. } => Some((format!("CharaFigure/{id}"), file)),
            _ => None,
        }
    }
    pub fn compile(&self, lines: &mut Vec<String>, speaker: &mut String) -> Result<()> {
        match self {
            Self::Back { id, file } => {
                ensure!(
                    (900000..1000000).contains(id)
                        && (file.ends_with(".png") || file.ends_with(".jpg")),
                    "invalid background"
                );
                lines.push(format!("[scene {id}]"));
            }
            Self::Show { id, file, position } => {
                ensure!(
                    (1700000000..1800000000).contains(id) && file.ends_with(".png"),
                    "invalid figure"
                );
                let (l, p) = position.slot();
                lines.extend([
                    format!("[charaFadeout {l} 0]"),
                    format!("[charaSet {l} {id} 0 Actor{l}]"),
                    format!("[charaFace {l} 0]"),
                    format!("[charaFadein {l} 0.2 {p}]"),
                ]);
            }
            Self::Hide { position } => {
                lines.push(format!("[charaFadeout {} 0.2]", position.slot().0))
            }
            Self::Speaker { name } => {
                ensure!(
                    name.len() <= 96
                        && !name.contains(['[', ']', '＠', '？'])
                        && !name.chars().any(char::is_control),
                    "unsafe speaker"
                );
                speaker.clone_from(name);
            }
            Self::NativeBgm { cue } => lines.push(resident("bgm", cue)?),
            Self::NativeSe { cue } => lines.push(resident("se", cue)?),
            Self::StopNativeBgm { cue } => lines.push(resident("bgmStop", cue)?),
            Self::StopNativeSe { cue } => lines.push(resident("seStop", cue)?),
            Self::StopBgm { cue } => {
                ensure!(valid_bgm(cue), "invalid stop cue");
                lines.push(format!("[bgmStop {cue} 0.1]"));
            }
            Self::Voice {
                bank,
                cue,
                input_gain,
                ..
            } => {
                ensure!(
                    (100000..=999999).contains(bank)
                        && valid_voice(cue)
                        && input_gain
                            .is_none_or(|gain| gain.is_finite() && gain > 0.0 && gain <= 1.0),
                    "invalid voice cue"
                );
                lines.push(format!("[voice {bank}_{cue}]"));
            }
            Self::Sound {
                kind,
                cue,
                input_gain,
                loop_start,
                loop_end,
                ..
            } => {
                ensure!(
                    input_gain.is_none_or(|gain| gain.is_finite() && gain > 0.0 && gain <= 1.0),
                    "invalid audio input gain"
                );
                ensure!(
                    match (loop_start, loop_end) {
                        (None, None) => true,
                        (Some(start), Some(end)) => start < end,
                        _ => false,
                    },
                    "invalid audio loop points"
                );
                ensure!(
                    key(cue)
                        && match kind {
                            Sound::Bgm => valid_bgm(cue),
                            Sound::Se => valid_se(cue),
                        },
                    "invalid reserved audio cue"
                );
                // External effect sheets are not searched by the resident se command.
                lines.push(match kind {
                    Sound::Bgm => format!("[bgm {cue} 0.1]"),
                    Sound::Se => format!("[cueSe SE_{} {cue}]", cue.split_once('_').unwrap().0),
                });
            }
        }
        Ok(())
    }
}

pub(super) fn collect(
    s: &Scene,
    root: &Path,
    files: &mut Files,
    images: &mut Map<String, String>,
) -> Result<()> {
    let mut prior = 0;
    for event in &s.timeline {
        ensure!(
            (prior..=s.dialogue.len()).contains(&event.at),
            "timeline order or page"
        );
        prior = event.at;
        let (file, audio) = if let Some((path, file)) = event.action.image() {
            if let Some(old) = images.insert(path, file.to_owned()) {
                ensure!(old == file, "image ID reused")
            }
            (file, false)
        } else if let Cue::Sound { file, cue, .. } = &event.action {
            let path = event.action.audio().context("missing audio path")?;
            let binding = format!("{cue}/{file}");
            if let Some(old) = images.insert(path, binding.clone()) {
                ensure!(old == binding, "audio slot reused");
            }
            (file.as_str(), true)
        } else if let Cue::Voice {
            file: Some(file), ..
        } = &event.action
        {
            (file.as_str(), true)
        } else {
            continue;
        };
        media(file, audio)?;
        let path = format!("assets/{file}");
        if !files.contains_key(&path) {
            files.insert(path.clone(), local(root, &path)?);
        }
    }
    Ok(())
}
