//! Headless audio engine foundation for Clippy's music sketchpad.
//!
//! This crate starts with a deterministic, allocation-light offline renderer:
//! a versioned project model, a subtractive synth voice per note, a stereo
//! mixer, and 16/24-bit PCM WAV export. Real-time device output, MIDI input,
//! sampling, and effects build on the same project and render path.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
pub const DEFAULT_TEMPO_BPM: f64 = 120.0;
pub const PROJECT_FILE_NAME: &str = "project.clippy.json";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub enum AudioError {
    InvalidProject(String),
    Serialize(String),
    Deserialize(String),
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidProject(message) => write!(f, "invalid project: {message}"),
            Self::Serialize(message) => write!(f, "failed to serialize project: {message}"),
            Self::Deserialize(message) => write!(f, "failed to parse project: {message}"),
            Self::Io { path, source } => {
                write!(f, "audio file error at {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for AudioError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub name: String,
    pub tempo_bpm: f64,
    pub sample_rate: u32,
    pub master_gain: f64,
    pub tracks: Vec<Track>,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            name: "Untitled".to_owned(),
            tempo_bpm: DEFAULT_TEMPO_BPM,
            sample_rate: DEFAULT_SAMPLE_RATE,
            master_gain: 0.8,
            tracks: Vec::new(),
        }
    }
}

impl Project {
    /// Builds a short, deterministic demo sketch for smoke tests and previews.
    pub fn demo() -> Self {
        let lead = Track {
            name: "Lead".to_owned(),
            instrument: Instrument::Synth(SynthPatch {
                waveform: Waveform::Square,
                attack: 0.005,
                decay: 0.08,
                sustain: 0.55,
                release: 0.12,
            }),
            gain: 0.35,
            pan: -0.25,
            muted: false,
            solo: false,
            notes: [60, 64, 67, 72, 67, 64, 60, 64]
                .into_iter()
                .enumerate()
                .map(|(index, pitch)| MidiNote {
                    pitch,
                    velocity: 95,
                    start_beat: index as f64 * 0.5,
                    length_beats: 0.42,
                })
                .collect(),
        };
        let bass = Track {
            name: "Bass".to_owned(),
            instrument: Instrument::Synth(SynthPatch {
                waveform: Waveform::Triangle,
                attack: 0.01,
                decay: 0.15,
                sustain: 0.7,
                release: 0.2,
            }),
            gain: 0.45,
            pan: 0.15,
            muted: false,
            solo: false,
            notes: [36, 36, 43, 43]
                .into_iter()
                .enumerate()
                .map(|(index, pitch)| MidiNote {
                    pitch,
                    velocity: 105,
                    start_beat: index as f64,
                    length_beats: 0.9,
                })
                .collect(),
        };

        Self {
            name: "Clippy demo".to_owned(),
            master_gain: 0.75,
            tracks: vec![lead, bass],
            ..Self::default()
        }
    }

    /// Checks every field that could make rendering invalid or non-finite.
    pub fn validate(&self) -> Result<(), AudioError> {
        let invalid = |message: &str| Err(AudioError::InvalidProject(message.to_owned()));

        if self.schema_version != SCHEMA_VERSION {
            return Err(AudioError::InvalidProject(format!(
                "unsupported schema_version {} (expected {SCHEMA_VERSION})",
                self.schema_version
            )));
        }
        if self.name.trim().is_empty() {
            return invalid("name must not be empty");
        }
        if !self.tempo_bpm.is_finite() || self.tempo_bpm <= 0.0 || self.tempo_bpm > 1000.0 {
            return invalid("tempo_bpm must be finite and in (0, 1000]");
        }
        if !(8_000..=192_000).contains(&self.sample_rate) {
            return invalid("sample_rate must be between 8000 and 192000");
        }
        if !self.master_gain.is_finite() || !(0.0..=4.0).contains(&self.master_gain) {
            return invalid("master_gain must be finite and in [0, 4]");
        }
        if self.tracks.len() > 64 {
            return invalid("at most 64 tracks are supported");
        }

        for (index, track) in self.tracks.iter().enumerate() {
            if track.name.trim().is_empty() {
                return invalid(&format!("track {index} has an empty name"));
            }
            if !track.gain.is_finite() || !(0.0..=4.0).contains(&track.gain) {
                return invalid(&format!("track {index} gain must be in [0, 4]"));
            }
            if !track.pan.is_finite() || !(-1.0..=1.0).contains(&track.pan) {
                return invalid(&format!("track {index} pan must be in [-1, 1]"));
            }
            let Instrument::Synth(patch) = &track.instrument;
            for (label, value) in [
                ("attack", patch.attack),
                ("decay", patch.decay),
                ("release", patch.release),
            ] {
                if !value.is_finite() || value < 0.0 || value > 60.0 {
                    return invalid(&format!(
                        "track {index} synth {label} must be finite and in [0, 60]"
                    ));
                }
            }
            if !patch.sustain.is_finite() || !(0.0..=1.0).contains(&patch.sustain) {
                return invalid(&format!("track {index} synth sustain must be in [0, 1]"));
            }
            for (note_index, note) in track.notes.iter().enumerate() {
                if note.velocity == 0 || note.velocity > 127 {
                    return invalid(&format!(
                        "track {index} note {note_index} velocity must be in [1, 127]"
                    ));
                }
                if !note.start_beat.is_finite() || note.start_beat < 0.0 {
                    return invalid(&format!(
                        "track {index} note {note_index} start_beat must be finite and non-negative"
                    ));
                }
                if !note.length_beats.is_finite() || note.length_beats <= 0.0 {
                    return invalid(&format!(
                        "track {index} note {note_index} length_beats must be finite and positive"
                    ));
                }
            }
        }

        Ok(())
    }

    pub fn to_json(&self) -> Result<String, AudioError> {
        self.validate()?;
        serde_json::to_string_pretty(self).map_err(|error| AudioError::Serialize(error.to_string()))
    }

    pub fn from_json(json: &str) -> Result<Self, AudioError> {
        let project: Self = serde_json::from_str(json)
            .map_err(|error| AudioError::Deserialize(error.to_string()))?;
        project.validate()?;
        Ok(project)
    }

    /// Returns the last beat at which an audible note ends, or 0 when silent.
    pub fn audible_end_beat(&self) -> f64 {
        let any_solo = self.tracks.iter().any(|track| track.solo);
        self.tracks
            .iter()
            .filter(|track| !track.muted && (!any_solo || track.solo))
            .flat_map(|track| track.notes.iter())
            .map(|note| note.start_beat + note.length_beats)
            .fold(0.0, f64::max)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub name: String,
    pub instrument: Instrument,
    pub gain: f64,
    pub pan: f64,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
    pub notes: Vec<MidiNote>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Instrument {
    Synth(SynthPatch),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SynthPatch {
    pub waveform: Waveform,
    pub attack: f64,
    pub decay: f64,
    pub sustain: f64,
    pub release: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Waveform {
    Sine,
    Triangle,
    Saw,
    Square,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MidiNote {
    pub pitch: u8,
    pub velocity: u8,
    pub start_beat: f64,
    pub length_beats: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Render {
    pub sample_rate: u32,
    pub channels: u16,
    /// Interleaved stereo samples in `[-1.0, 1.0]` after clamping.
    pub samples: Vec<f32>,
}

impl Render {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }

    pub fn duration_seconds(&self) -> f64 {
        self.frames() as f64 / self.sample_rate as f64
    }

    pub fn to_wav_bytes(&self, depth: BitDepth) -> Result<Vec<u8>, AudioError> {
        let bytes_per_sample = depth.bytes_per_sample();
        let data_len = self
            .samples
            .len()
            .checked_mul(bytes_per_sample)
            .ok_or_else(|| AudioError::InvalidProject("render is too large for WAV".to_owned()))?;
        let data_len_u32 = u32::try_from(data_len)
            .map_err(|_| AudioError::InvalidProject("render exceeds WAV 4 GiB limit".to_owned()))?;
        let riff_size = 36u32.checked_add(data_len_u32).ok_or_else(|| {
            AudioError::InvalidProject("render exceeds WAV 4 GiB limit".to_owned())
        })?;
        let block_align = self
            .channels
            .checked_mul(bytes_per_sample as u16)
            .ok_or_else(|| AudioError::InvalidProject("invalid channel count".to_owned()))?;
        let byte_rate = self
            .sample_rate
            .checked_mul(u32::from(block_align))
            .ok_or_else(|| AudioError::InvalidProject("invalid WAV byte rate".to_owned()))?;

        let mut out = Vec::with_capacity(44 + data_len);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&self.channels.to_le_bytes());
        out.extend_from_slice(&self.sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&(bytes_per_sample as u16 * 8).to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len_u32.to_le_bytes());

        for &sample in &self.samples {
            let sample = f64::from(sample.clamp(-1.0, 1.0));
            match depth {
                BitDepth::Bits16 => {
                    let quantized = (sample * 32_767.0).round() as i16;
                    out.extend_from_slice(&quantized.to_le_bytes());
                }
                BitDepth::Bits24 => {
                    let quantized = (sample * 8_388_607.0).round() as i32;
                    let bytes = quantized.to_le_bytes();
                    out.extend_from_slice(&bytes[..3]);
                }
            }
        }

        Ok(out)
    }

    pub fn write_wav(&self, path: impl AsRef<Path>, depth: BitDepth) -> Result<(), AudioError> {
        let path = path.as_ref();
        let bytes = self.to_wav_bytes(depth)?;
        write_atomic(path, &bytes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitDepth {
    Bits16,
    Bits24,
}

impl BitDepth {
    pub fn bytes_per_sample(self) -> usize {
        match self {
            Self::Bits16 => 2,
            Self::Bits24 => 3,
        }
    }
}

/// Renders an entire project offline to a stereo buffer.
///
/// The render is deterministic and includes each note's full release tail.
/// Muted tracks are skipped, and when any track is soloed only soloed tracks
/// contribute.
pub fn render_project(project: &Project) -> Result<Render, AudioError> {
    project.validate()?;

    let sample_rate = project.sample_rate;
    let sr = f64::from(sample_rate);
    let seconds_per_beat = 60.0 / project.tempo_bpm;
    let any_solo = project.tracks.iter().any(|track| track.solo);

    let mut total_frames = 0usize;
    for track in &project.tracks {
        if track.muted || (any_solo && !track.solo) {
            continue;
        }
        let Instrument::Synth(patch) = &track.instrument;
        let release_frames = seconds_to_frames(patch.release, sr);
        for note in &track.notes {
            let start_frame = beat_to_frames(note.start_beat, seconds_per_beat, sr);
            let length_frames = seconds_to_frames(note.length_beats * seconds_per_beat, sr).max(1);
            total_frames = total_frames.max(start_frame + length_frames + release_frames);
        }
    }

    let mut mix = vec![0.0f64; total_frames * 2];

    for track in &project.tracks {
        if track.muted || (any_solo && !track.solo) {
            continue;
        }
        let Instrument::Synth(patch) = &track.instrument;
        let attack_frames = seconds_to_frames(patch.attack, sr) as f64;
        let decay_frames = seconds_to_frames(patch.decay, sr) as f64;
        let release_frames = seconds_to_frames(patch.release, sr);
        let pan_angle = (track.pan + 1.0) * std::f64::consts::FRAC_PI_4;
        let left_gain = pan_angle.cos();
        let right_gain = pan_angle.sin();
        let track_gain = track.gain * project.master_gain;

        for note in &track.notes {
            let start_frame = beat_to_frames(note.start_beat, seconds_per_beat, sr);
            let length_frames = seconds_to_frames(note.length_beats * seconds_per_beat, sr).max(1);
            let total_note_frames = length_frames + release_frames;
            if start_frame >= total_frames {
                continue;
            }

            let frequency = midi_to_hz(note.pitch);
            let velocity = f64::from(note.velocity) / 127.0;
            let note_off_level = adsr_level(
                length_frames as f64,
                attack_frames,
                decay_frames,
                patch.sustain,
            );

            for offset in 0..total_note_frames {
                let frame = start_frame + offset;
                if frame >= total_frames {
                    break;
                }
                let envelope = if offset < length_frames {
                    adsr_level(offset as f64, attack_frames, decay_frames, patch.sustain)
                } else if release_frames > 0 {
                    let progress = (offset - length_frames + 1) as f64 / release_frames as f64;
                    note_off_level * (1.0 - progress).max(0.0)
                } else {
                    0.0
                };
                if envelope <= 0.0 {
                    continue;
                }

                let cycles = frequency * offset as f64 / sr;
                let sample =
                    waveform_sample(patch.waveform, cycles) * envelope * velocity * track_gain;
                mix[frame * 2] += sample * left_gain;
                mix[frame * 2 + 1] += sample * right_gain;
            }
        }
    }

    let samples = mix
        .into_iter()
        .map(|sample| sample.clamp(-1.0, 1.0) as f32)
        .collect();

    Ok(Render {
        sample_rate,
        channels: 2,
        samples,
    })
}

/// Renders a project and writes a WAV file, returning the render metadata.
pub fn export_wav(
    project: &Project,
    out_path: impl AsRef<Path>,
    depth: BitDepth,
) -> Result<Render, AudioError> {
    let render = render_project(project)?;
    render.write_wav(out_path, depth)?;
    Ok(render)
}

/// Writes `project.clippy.json` atomically inside `folder`.
pub fn save_project(folder: impl AsRef<Path>, project: &Project) -> Result<PathBuf, AudioError> {
    let folder = folder.as_ref();
    fs::create_dir_all(folder).map_err(|source| AudioError::Io {
        path: folder.to_path_buf(),
        source,
    })?;
    let path = folder.join(PROJECT_FILE_NAME);
    let json = project.to_json()?;
    write_atomic(&path, json.as_bytes())?;
    Ok(path)
}

/// Loads and validates `project.clippy.json` from `folder`.
pub fn load_project(folder: impl AsRef<Path>) -> Result<Project, AudioError> {
    let path = folder.as_ref().join(PROJECT_FILE_NAME);
    let json = fs::read_to_string(&path).map_err(|source| AudioError::Io {
        path: path.clone(),
        source,
    })?;
    Project::from_json(&json)
}

fn midi_to_hz(pitch: u8) -> f64 {
    440.0 * 2.0_f64.powf((f64::from(pitch) - 69.0) / 12.0)
}

fn waveform_sample(waveform: Waveform, cycles: f64) -> f64 {
    let phase = cycles.fract();
    match waveform {
        Waveform::Sine => (std::f64::consts::TAU * phase).sin(),
        Waveform::Triangle => 1.0 - 4.0 * (phase - 0.5).abs(),
        Waveform::Saw => 2.0 * phase - 1.0,
        Waveform::Square => {
            if phase < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
    }
}

fn adsr_level(frame: f64, attack_frames: f64, decay_frames: f64, sustain: f64) -> f64 {
    if attack_frames > 0.0 && frame < attack_frames {
        frame / attack_frames
    } else if decay_frames > 0.0 && frame < attack_frames + decay_frames {
        1.0 - (1.0 - sustain) * ((frame - attack_frames) / decay_frames)
    } else if attack_frames > 0.0 || decay_frames > 0.0 {
        sustain
    } else {
        1.0
    }
}

fn seconds_to_frames(seconds: f64, sample_rate: f64) -> usize {
    (seconds.max(0.0) * sample_rate).round() as usize
}

fn beat_to_frames(beats: f64, seconds_per_beat: f64, sample_rate: f64) -> usize {
    seconds_to_frames(beats * seconds_per_beat, sample_rate)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), AudioError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(".clippy-audio-tmp-{}-{unique}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)
        .map_err(|source| AudioError::Io {
            path: temp_path.clone(),
            source,
        })?;
    let result = (|| -> Result<(), AudioError> {
        file.write_all(bytes).map_err(|source| AudioError::Io {
            path: temp_path.clone(),
            source,
        })?;
        file.sync_all().map_err(|source| AudioError::Io {
            path: temp_path.clone(),
            source,
        })?;
        Ok(())
    })();
    drop(file);
    if let Err(error) = result {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }

    #[cfg(windows)]
    if path.exists() {
        if let Err(source) = fs::remove_file(path) {
            let _ = fs::remove_file(&temp_path);
            return Err(AudioError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    }

    fs::rename(&temp_path, path).map_err(|source| {
        let _ = fs::remove_file(&temp_path);
        AudioError::Io {
            path: path.to_path_buf(),
            source,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn renders_demo_deterministically_and_audibly() {
        let project = Project::demo();
        let first = render_project(&project).unwrap();
        let second = render_project(&project).unwrap();

        assert_eq!(first, second);
        assert_eq!(first.channels, 2);
        assert_eq!(first.sample_rate, 48_000);
        assert!(first.frames() > 48_000);
        assert!(first.samples.iter().any(|sample| sample.abs() > 0.01));
        assert!(first.samples.iter().all(|sample| sample.abs() <= 1.0));
    }

    #[test]
    fn mute_and_solo_control_audibility() {
        let mut project = Project::demo();
        for track in &mut project.tracks {
            track.muted = true;
        }
        let silent = render_project(&project).unwrap();
        assert_eq!(silent.frames(), 0);

        project.tracks[1].muted = false;
        project.tracks[1].solo = true;
        project.tracks[0].muted = false;
        let only_solo = render_project(&project).unwrap();
        let mut just_bass = project.clone();
        just_bass.tracks[0].muted = true;
        let bass_only = render_project(&just_bass).unwrap();
        assert_eq!(only_solo, bass_only);
    }

    #[test]
    fn tempo_changes_rendered_duration() {
        let fast = Project {
            tempo_bpm: 240.0,
            ..Project::demo()
        };
        let slow = Project {
            tempo_bpm: 60.0,
            ..Project::demo()
        };
        let fast_render = render_project(&fast).unwrap();
        let slow_render = render_project(&slow).unwrap();
        assert!(fast_render.frames() * 3 < slow_render.frames());
    }

    #[test]
    fn project_json_round_trips_and_validates() {
        let project = Project::demo();
        let json = project.to_json().unwrap();
        let loaded = Project::from_json(&json).unwrap();
        assert_eq!(loaded, project);

        let mut invalid = project;
        invalid.schema_version = 99;
        assert!(matches!(
            invalid.to_json().unwrap_err(),
            AudioError::InvalidProject(_)
        ));

        let mut bad_note = Project::demo();
        bad_note.tracks[0].notes[0].length_beats = 0.0;
        assert!(matches!(
            render_project(&bad_note).unwrap_err(),
            AudioError::InvalidProject(_)
        ));
    }

    #[test]
    fn saves_and_loads_project_folder_atomically() {
        let root = temp_dir("project");
        let project = Project::demo();
        let path = save_project(&root, &project).unwrap();
        assert_eq!(path, root.join(PROJECT_FILE_NAME));
        assert_eq!(load_project(&root).unwrap(), project);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn wav_export_has_pcm_headers_for_16_and_24_bit() {
        let project = Project::demo();
        let render = render_project(&project).unwrap();

        let bytes16 = render.to_wav_bytes(BitDepth::Bits16).unwrap();
        assert_eq!(&bytes16[0..4], b"RIFF");
        assert_eq!(&bytes16[8..12], b"WAVE");
        assert_eq!(u16::from_le_bytes([bytes16[22], bytes16[23]]), 2);
        assert_eq!(u16::from_le_bytes([bytes16[34], bytes16[35]]), 16);
        let data_len16 =
            u32::from_le_bytes([bytes16[40], bytes16[41], bytes16[42], bytes16[43]]) as usize;
        assert_eq!(data_len16, render.samples.len() * 2);
        assert_eq!(bytes16.len(), 44 + data_len16);

        let bytes24 = render.to_wav_bytes(BitDepth::Bits24).unwrap();
        assert_eq!(u16::from_le_bytes([bytes24[34], bytes24[35]]), 24);
        let data_len24 =
            u32::from_le_bytes([bytes24[40], bytes24[41], bytes24[42], bytes24[43]]) as usize;
        assert_eq!(data_len24, render.samples.len() * 3);
        assert_eq!(bytes24.len(), 44 + data_len24);
    }

    #[test]
    fn exports_wav_file() {
        let root = temp_dir("wav");
        let out = root.join("demo.wav");
        let render = export_wav(&Project::demo(), &out, BitDepth::Bits16).unwrap();
        let bytes = fs::read(&out).unwrap();
        assert_eq!(bytes.len(), 44 + render.samples.len() * 2);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn empty_project_renders_silence() {
        let project = Project::default();
        let render = render_project(&project).unwrap();
        assert_eq!(render.frames(), 0);
        assert!(render.samples.is_empty());
    }

    fn temp_dir(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "clippy-audio-{label}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }
}
