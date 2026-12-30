//! In-memory fixtures for the UI review. No CLI calls or project file access.
pub(crate) const GROUPS: [&str; 2] = ["LLM", "ComfyUI"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Op {
    Start,
    Stop,
    Restart,
    Delete,
    DeleteVolumes,
    Switch,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pod {
    Running,
    Stopped,
    Missing,
    Offline,
}
impl Pod {
    pub(crate) fn active(self) -> bool {
        matches!(self, Self::Running | Self::Offline)
    }
}

#[derive(Debug)]
pub(crate) struct Profile {
    pub name: String,
    pub group: &'static str,
    pub engine: &'static str,
    pub gpu: &'static str,
    pub volume: usize,
    pub pod: Pod,
    pub hourly: f32,
}
#[derive(Debug)]
pub(crate) struct Volume {
    pub name: &'static str,
    pub dc: &'static str,
    pub gb: Option<u32>,
}

#[derive(Debug)]
pub(crate) struct Demo {
    pub profiles: Vec<Profile>,
    pub volumes: Vec<Volume>,
    pub current: usize,
    last_by_group: std::collections::HashMap<&'static str, usize>,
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
            last_by_group: std::collections::HashMap::default(),
        }
    }
}
impl Demo {
    pub(crate) fn metrics(&self) -> [f32; 4] {
        let rate: f32 = self
            .profiles
            .iter()
            .filter(|p| p.pod.active())
            .map(|p| p.hourly)
            .sum();
        // The example invoice represents two hours of usage.
        [124.58, rate * 2., rate, 250.]
    }

    pub(crate) fn can_start_profile(&self) -> bool {
        let p = self.profile();
        !p.pod.active() && self.volumes[p.volume].gb.is_some()
    }

    pub(crate) fn permits(&self, op: Op, selected: &[usize]) -> bool {
        if selected.is_empty() && op != Op::Switch {
            return false;
        }
        match op {
            Op::Switch => self.can_start_profile() && self.active_on_volume().is_some(),
            Op::DeleteVolumes => selected.iter().all(|&id| {
                self.volumes.get(id).is_some_and(|v| v.gb.is_some())
                    && !self
                        .profiles
                        .iter()
                        .any(|p| p.volume == id && p.pod.active())
            }),
            Op::Start => selected.iter().all(|&id| {
                self.profiles
                    .get(id)
                    .is_some_and(|p| p.pod == Pod::Stopped && self.volumes[p.volume].gb.is_some())
            }),
            Op::Delete => selected
                .iter()
                .all(|&id| self.profiles.get(id).is_some_and(|p| p.pod != Pod::Missing)),
            Op::Stop | Op::Restart => selected
                .iter()
                .all(|&id| self.profiles.get(id).is_some_and(|p| p.pod.active())),
        }
    }

    /// Validate the entire selection before changing any item.
    pub(crate) fn execute(&mut self, op: Op, selected: &[usize]) -> Result<(), &'static str> {
        if !self.permits(op, selected) {
            return Err("Invalid selection");
        }
        match op {
            Op::Switch => {
                let active = self.active_on_volume().ok_or("No active pod")?;
                self.profiles[active].pod = Pod::Missing;
                self.profiles[self.current].pod = Pod::Running;
            }
            Op::DeleteVolumes => {
                for &id in selected {
                    self.volumes[id].gb = None;
                }
            }
            Op::Start | Op::Stop | Op::Restart | Op::Delete => {
                for &id in selected {
                    let p = &mut self.profiles[id];
                    p.pod = match op {
                        Op::Delete => Pod::Missing,
                        Op::Stop => Pod::Stopped,
                        Op::Restart if p.engine == "vLLM" => Pod::Offline,
                        _ => Pod::Running,
                    };
                }
            }
        }
        Ok(())
    }

    pub(crate) fn profile(&self) -> &Profile {
        &self.profiles[self.current]
    }

    pub(crate) fn last_profile(&self, group: &str) -> Option<usize> {
        self.last_by_group
            .get(group)
            .copied()
            .or_else(|| self.profiles.iter().position(|p| p.group == group))
    }

    pub(crate) fn select(&mut self, index: usize) {
        self.current = index;
        self.last_by_group.insert(self.profile().group, index);
    }

    /// A running pod can only be reused on the same volume.
    pub(crate) fn active_on_volume(&self) -> Option<usize> {
        self.profiles
            .iter()
            .position(|p| p.pod.active() && p.volume == self.profile().volume)
    }

    /// Navigation can cross group boundaries without reusing a pod.
    pub(crate) fn active_navigation_target(&self) -> Option<usize> {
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
    pub(crate) fn resize_cost(&self, i: usize, input: &str) -> Option<(u32, f64)> {
        let gb = input.parse::<u32>().ok()?;
        let old = self.volumes[i].gb?;
        (gb > old).then(|| (gb, f64::from(gb - old) * 0.07))
    }
    pub(crate) fn valid_name(&self, input: &str) -> bool {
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
