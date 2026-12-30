//! Freeze a validated change for review before sending any write request.
use super::retry::{self, Policy};
use crate::domain::{PodId, VolumeId};
use runpod_cockpit::runpod::{
    Snapshot,
    catalog::{Center, Offer},
    images::Template,
    operations::{Action, Change},
    start::Failure,
};

#[derive(Clone, Debug)]
pub(crate) enum Draft {
    Pod(PodId, Action),
    Rename(PodId),
    Deploy(usize),
    NewVolume,
    EditVolume(VolumeId),
    DeleteVolume(VolumeId),
}

#[derive(Clone, Debug)]
pub(crate) enum Edit {
    Name(String),
    Image(String),
    Template(bool),
    Size(String),
    Location(String),
    Tier(String),
    Mount(Option<String>),
    Ssh(bool),
    AutoMigrate(bool),
    CopyDisk(bool),
    Retry(bool),
    Delay(u64),
    Confirmation(String),
}

#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent form checkboxes, not states of one machine"
)]
pub(crate) struct Form {
    pub deploy_error: Option<Failure>,
    pub retry: Policy,
    pub deploy_attempt: u32,
    pub retry_wait: Option<std::time::Instant>,
    pub draft: Draft,
    pub name: String,
    pub image: String,
    pub selected_image: Option<Template>,
    pub replacement: Option<Offer>,
    pub migration: Option<runpod_cockpit::runpod::migration::Plan>,
    pub template: bool,
    pub size: String,
    size_edited: bool,
    pub location: String,
    pub tier: String,
    pub mount: Option<String>,
    pub ssh: bool,
    pub auto_migrate: bool,
    pub copy_disk: bool,
    pub offer: Option<Offer>,
    pub review: Option<Change>,
    pub review_requested: bool,
    pub confirmation: String,
}

impl Form {
    pub(crate) fn new(
        draft: Draft,
        snapshot: &Snapshot,
        offers: &[Offer],
        centers: &[Center],
    ) -> Option<Self> {
        let mut form = Self {
            deploy_error: None,
            retry: Policy::default(),
            deploy_attempt: 0,
            retry_wait: None,
            draft,
            name: String::new(),
            image: String::new(),
            selected_image: None,
            replacement: None,
            migration: None,
            template: false,
            size: "20".into(),
            size_edited: false,
            location: String::new(),
            tier: String::new(),
            mount: None,
            ssh: false,
            auto_migrate: false,
            copy_disk: false,
            offer: None,
            review: None,
            review_requested: false,
            confirmation: String::new(),
        };
        match &form.draft {
            Draft::Pod(id, _) | Draft::Rename(id) => {
                let pod = snapshot.pods.as_ref().ok()?.iter().find(|p| p.id == *id)?;
                form.name = pod.name.clone();
                form.location = pod.location.clone().unwrap_or_default();
                if matches!(form.draft, Draft::Pod(_, Action::Start)) {
                    form.migration =
                        runpod_cockpit::runpod::migration::Plan::available(pod, snapshot);
                }
            }
            Draft::Deploy(index) => {
                let offer = offers.get(*index)?;
                form.location.clone_from(&offer.location.id);
                form.offer = Some(offer.clone());
            }
            Draft::NewVolume => {
                let center = centers.first()?;
                form.location.clone_from(&center.id);
                form.tier.clone_from(center.network_volume_types.first()?);
            }
            Draft::EditVolume(id) | Draft::DeleteVolume(id) => {
                let volume = snapshot
                    .volumes
                    .as_ref()
                    .ok()?
                    .iter()
                    .find(|v| v.id == *id)?;
                form.name = volume.name.clone();
                form.location = volume.location.clone();
                form.size = volume.size.to_string();
                form.tier = volume.tier.clone();
            }
        }
        if matches!(form.draft, Draft::Pod(..) | Draft::DeleteVolume(_)) {
            form.review(snapshot);
            form.review.as_ref()?;
        }
        Some(form)
    }

    pub(crate) fn edit(&mut self, event: Edit, centers: &[Center]) {
        if let Edit::CopyDisk(value) = event {
            self.copy_disk = value;
            return;
        }
        if let Edit::Retry(value) = event {
            if matches!(self.draft, Draft::Deploy(_)) {
                self.retry.enabled = value;
                if !self.retry.enabled {
                    self.retry_wait = None;
                }
            }
            return;
        }
        if let Edit::Delay(value) = event {
            if matches!(self.draft, Draft::Deploy(_)) {
                self.retry.set_seconds(value);
                if self.retry_wait.is_some() {
                    self.retry_wait = Some(
                        std::time::Instant::now()
                            + std::time::Duration::from_secs(self.retry.seconds),
                    );
                }
            }
            return;
        }
        if let Edit::AutoMigrate(value) = event {
            if matches!(self.draft, Draft::Pod(_, Action::Start)) {
                self.auto_migrate = value;
            }
            return;
        }
        if self.review.is_some() {
            if let Edit::Confirmation(text) = event {
                self.confirmation = text;
            }
            return;
        }
        match event {
            Edit::Name(value) => self.name = value,
            Edit::Image(value) => {
                self.image = value;
                self.selected_image = None;
            }
            Edit::Template(value) => {
                self.template = value;
                self.image = self
                    .selected_image
                    .as_ref()
                    .map(|item| {
                        if value {
                            item.id.clone()
                        } else {
                            item.image.clone()
                        }
                    })
                    .unwrap_or_default();
            }
            Edit::Size(value) => {
                self.size = value;
                self.size_edited = true;
            }
            Edit::Location(value) => {
                self.location = value;
                self.tier = centers
                    .iter()
                    .find(|dc| dc.id == self.location)
                    .and_then(|dc| dc.network_volume_types.first())
                    .cloned()
                    .unwrap_or_default();
            }
            Edit::Tier(value) => self.tier = value,
            Edit::Mount(id) => self.mount = id,
            Edit::Ssh(enabled) => self.ssh = enabled,
            Edit::Confirmation(_)
            | Edit::AutoMigrate(_)
            | Edit::CopyDisk(_)
            | Edit::Retry(_)
            | Edit::Delay(_) => (),
        }
    }

    pub(crate) fn choose_image(&mut self, item: &Template, as_template: bool) {
        self.template = as_template;
        self.image = if as_template {
            item.id.clone()
        } else {
            item.image.clone()
        };
        // Keep a larger user-specified disk, but honor the suggested minimum.
        if !self.size_edited || self.size.parse::<u32>().unwrap_or_default() < item.disk {
            self.size = item.disk.max(1).to_string();
            self.size_edited = false;
        }
        self.selected_image = Some(item.clone());
    }

    pub(crate) fn change(&self) -> Option<Change> {
        let name = self.name.trim().to_owned();
        Some(match &self.draft {
            Draft::Pod(id, action) => Change::Pod {
                id: id.to_string(),
                action: *action,
            },
            Draft::Rename(id) => Change::RenamePod {
                id: id.to_string(),
                name,
            },
            Draft::Deploy(_) => Change::Deploy {
                offer: self.offer.clone()?,
                name,
                image: self.image.trim().into(),
                template: self.template,
                disk: self.size.parse().ok()?,
                volume: self.mount.clone(),
                ssh: self.ssh,
            },
            Draft::NewVolume => Change::CreateVolume {
                name,
                location: self.location.clone(),
                tier: self.tier.clone(),
                size: self.size.parse().ok()?,
            },
            Draft::EditVolume(id) => Change::UpdateVolume {
                id: id.to_string(),
                name,
                size: self.size.parse().ok()?,
            },
            Draft::DeleteVolume(id) => Change::DeleteVolume { id: id.to_string() },
        })
    }

    pub(crate) fn review(&mut self, snapshot: &Snapshot) {
        self.review_requested = true;
        self.review = self.change().filter(|change| change.valid_for(snapshot));
    }

    pub(crate) fn editable(&self) -> bool {
        !matches!(self.draft, Draft::Pod(..) | Draft::DeleteVolume(_))
    }

    pub(crate) fn back(&mut self) {
        if self.editable() {
            self.deploy_error = None;
            self.retry_wait = None;
            self.deploy_attempt = 0;
            self.review = None;
            self.review_requested = false;
        }
    }

    pub(crate) fn begin_deploy(&mut self) {
        self.deploy_error = None;
        self.retry_wait = None;
        self.deploy_attempt = self.deploy_attempt.saturating_add(1).max(1);
    }

    pub(crate) fn deployment_failed(&mut self, error: Failure) {
        let capacity = matches!(error, Failure::Refused { capacity: true, .. });
        self.deploy_error = Some(error);
        if capacity && self.retry.enabled && self.deploy_attempt < retry::MAX_ATTEMPTS {
            self.retry_wait = Some(
                std::time::Instant::now() + std::time::Duration::from_secs(self.retry.seconds),
            );
        } else {
            self.retry_wait = None;
        }
    }

    pub(crate) fn retry_due(&self, now: std::time::Instant) -> bool {
        matches!(self.draft, Draft::Deploy(_)) && self.retry_wait.is_some_and(|at| at <= now)
    }

    pub(crate) fn confirmed(&self) -> Option<Change> {
        let change = self.review.as_ref()?;
        if change.deletion_id().is_some() && self.confirmation.trim() != self.name.trim() {
            return None;
        }
        Some(change.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runpod_cockpit::runpod::Snapshot;

    #[test]
    fn deletion_confirmation_accepts_the_visible_name_not_the_id() {
        let snapshot = Snapshot {
            pods: Ok(vec![]),
            volumes: Ok(serde_json::from_str(
                r#"[{"id":"vol_123","name":"models","type":"STANDARD",
                "size":10,"dataCenter":"EU-CZ-1"}]"#,
            )
            .unwrap()),
            balance: Ok(0.),
        };
        let mut form =
            Form::new(Draft::DeleteVolume("vol_123".into()), &snapshot, &[], &[]).unwrap();
        form.edit(Edit::Confirmation("vol_123".into()), &[]);
        assert!(form.confirmed().is_none());
        form.edit(Edit::Confirmation("models".into()), &[]);
        assert!(form.confirmed().is_some());
    }
}
