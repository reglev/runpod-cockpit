//! In-memory fixtures for the UI review. No CLI calls or project file access.
pub const GROUPS: [&str; 2] = ["LLM Profile", "ComfyUI Profile"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pod {
    Running,
    Stopped,
    Missing,
    Offline,
}
impl Pod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "Läuft",
            Self::Stopped => "Gestoppt",
            Self::Missing => "Entfernt",
            Self::Offline => "Tunnel fehlt",
        }
    }
    pub fn active(self) -> bool {
        matches!(self, Self::Running | Self::Offline)
    }
}

pub struct Profile {
    pub name: String,
    pub group: &'static str,
    pub engine: &'static str,
    pub gpu: &'static str,
    pub volume: usize,
    pub pod: Pod,
    pub hourly: f32,
}
pub struct Volume {
    pub name: &'static str,
    pub dc: &'static str,
    pub gb: Option<u32>,
}

pub struct Demo {
    pub profiles: Vec<Profile>,
    pub volumes: Vec<Volume>,
    pub current: usize,
    pub last: [usize; 2],
}
impl Default for Demo {
    fn default() -> Self {
        let profiles = [
            (
                "qwen-32b",
                0,
                "vLLM",
                "NVIDIA A100 • 80 GB",
                0,
                Pod::Running,
                1.64,
            ),
            (
                "llama-local",
                0,
                "Ollama",
                "RTX 4090 • 24 GB",
                0,
                Pod::Missing,
                0.69,
            ),
            (
                "mistral",
                0,
                "llama.cpp",
                "RTX 6000 Ada • 48 GB",
                1,
                Pod::Stopped,
                0.89,
            ),
            (
                "flux-studio",
                1,
                "ComfyUI",
                "RTX 5090 • 32 GB",
                2,
                Pod::Stopped,
                0.99,
            ),
            (
                "sdxl",
                1,
                "ComfyUI",
                "RTX 4090 • 24 GB",
                2,
                Pod::Missing,
                0.69,
            ),
        ]
        .into_iter()
        .map(|(name, g, engine, gpu, volume, pod, hourly)| Profile {
            name: name.into(),
            group: GROUPS[g],
            engine,
            gpu,
            volume,
            pod,
            hourly,
        })
        .collect();
        let volumes = [
            ("llm-models", "EU-RO-1", 240),
            ("inference", "EU-CZ-1", 80),
            ("comfy-assets", "US-KS-2", 150),
        ]
        .into_iter()
        .map(|(name, dc, size)| Volume {
            name,
            dc,
            gb: Some(size),
        })
        .collect();
        Self {
            profiles,
            volumes,
            current: 0,
            last: [0, 3],
        }
    }
}
impl Demo {
    pub fn profile(&self) -> &Profile {
        &self.profiles[self.current]
    }
    pub fn select(&mut self, index: usize) {
        self.current = index;
        self.last[usize::from(self.profile().group == GROUPS[1])] = index;
    }
    pub fn active_on_volume(&self) -> Option<usize> {
        self.profiles
            .iter()
            .position(|p| p.pod.active() && p.volume == self.profile().volume)
    }
    pub fn active_navigation_target(&self) -> Option<usize> {
        if self.profile().pod.active() {
            return None;
        }
        self.active_on_volume()
            .or_else(|| {
                self.profiles
                    .iter()
                    .position(|p| p.pod.active() && p.group == self.profile().group)
            })
            .or_else(|| self.profiles.iter().position(|p| p.pod.active()))
    }
    pub fn resize_cost(&self, i: usize, input: &str) -> Option<(u32, f64)> {
        let gb = input.parse::<u32>().ok()?;
        let old = self.volumes[i].gb?;
        (gb > old).then(|| (gb, f64::from(gb - old) * 0.07))
    }
    pub fn valid_name(&self, input: &str) -> bool {
        !input.is_empty()
            && input.len() <= 48
            && !input.starts_with('.')
            && input
                .chars()
                .all(|c| c.is_alphanumeric() || "-_ .".contains(c))
            && input.trim() == input
            && !self
                .profiles
                .iter()
                .any(|p| p.group == self.profile().group && p.name.eq_ignore_ascii_case(input))
    }
}
