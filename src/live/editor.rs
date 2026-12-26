//! Freeze a validated change for review before sending any write request.
use runpod_cockpit::runpod::{
    Snapshot,
    catalog::{Center, Offer},
    operations::{Action, Change},
};

#[derive(Clone, Debug)]
pub enum Draft {
    Pod(String, Action),
    Rename(String),
    Deploy(usize),
    NewVolume,
    EditVolume(String),
    DeleteVolume(String),
}

#[derive(Clone, Debug)]
pub enum Edit {
    Name(String),
    Image(String),
    Template(bool),
    Size(String),
    Location(String),
    Tier(String),
    Mount(Option<String>),
    Ssh(bool),
    Confirmation(String),
}

pub struct Form {
    pub draft: Draft,
    pub name: String,
    pub image: String,
    pub template: bool,
    pub size: String,
    pub location: String,
    pub tier: String,
    pub mount: Option<String>,
    pub ssh: bool,
    pub offer: Option<Offer>,
    pub review: Option<Change>,
    pub review_requested: bool,
    pub confirmation: String,
}

impl Form {
    pub fn new(
        draft: Draft,
        snapshot: &Snapshot,
        offers: &[Offer],
        centers: &[Center],
    ) -> Option<Self> {
        let mut form = Self {
            draft,
            name: String::new(),
            image: String::new(),
            template: false,
            size: "20".into(),
            location: String::new(),
            tier: String::new(),
            mount: None,
            ssh: false,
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
            }
            Draft::Deploy(index) => {
                let offer = offers.get(*index)?;
                form.location = offer.location.id.clone();
                form.offer = Some(offer.clone());
            }
            Draft::NewVolume => {
                let center = centers.first()?;
                form.location = center.id.clone();
                form.tier = center.network_volume_types.first()?.clone();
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

    pub fn edit(&mut self, event: Edit, centers: &[Center]) {
        if self.review.is_some() {
            if let Edit::Confirmation(text) = event {
                self.confirmation = text;
            }
            return;
        }
        match event {
            Edit::Name(value) => self.name = value,
            Edit::Image(value) => self.image = value,
            Edit::Template(value) => {
                self.template = value;
                self.image.clear();
            }
            Edit::Size(value) => self.size = value,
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
            Edit::Confirmation(_) => (),
        }
    }

    pub fn change(&self) -> Option<Change> {
        let name = self.name.trim().to_owned();
        Some(match &self.draft {
            Draft::Pod(id, action) => Change::Pod {
                id: id.clone(),
                action: *action,
            },
            Draft::Rename(id) => Change::RenamePod {
                id: id.clone(),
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
                id: id.clone(),
                name,
                size: self.size.parse().ok()?,
            },
            Draft::DeleteVolume(id) => Change::DeleteVolume { id: id.clone() },
        })
    }

    pub fn review(&mut self, snapshot: &Snapshot) {
        self.review_requested = true;
        self.review = self.change().filter(|change| change.valid_for(snapshot));
    }

    pub fn editable(&self) -> bool {
        !matches!(self.draft, Draft::Pod(..) | Draft::DeleteVolume(_))
    }

    pub fn back(&mut self) {
        if self.editable() {
            self.review = None;
            self.review_requested = false;
        }
    }

    pub fn confirmed(&self) -> Option<Change> {
        let change = self.review.as_ref()?;
        if change
            .deletion_id()
            .is_some_and(|id| id != self.confirmation.trim())
        {
            return None;
        }
        Some(change.clone())
    }
}
