use runpod_cockpit::runpod::{
    Snapshot,
    catalog::{Cloud, Offer, Stock},
};
use std::{sync::Arc, time::Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Sort {
    #[default]
    Stock,
    Price,
    Memory,
    Location,
    Model,
}

#[derive(Clone, Debug)]
pub(crate) enum Filter {
    Search(String),
    Cloud(Cloud),
    Count(u32),
    Memory(u32),
    Available(bool),
    WithVolume(bool),
    Auto(bool),
    Sort(Sort),
}

#[derive(Debug)]
pub(crate) struct Finder {
    pub offers: Arc<Vec<Offer>>,
    pub updated: Option<Instant>,
    pub search: String,
    pub cloud: Cloud,
    pub count: u32,
    pub memory: u32,
    pub available: bool,
    pub with_volume: bool,
    pub auto: bool,
    pub sort: Sort,
}

impl Default for Finder {
    fn default() -> Self {
        Self {
            offers: Arc::default(),
            updated: None,
            search: String::new(),
            cloud: Cloud::Secure,
            count: 1,
            memory: 0,
            available: true,
            with_volume: false,
            auto: false,
            sort: Sort::Stock,
        }
    }
}

impl Finder {
    /// Only changes to the requested machine configuration need a new API call.
    pub(crate) fn update(&mut self, filter: Filter) -> bool {
        let old = (self.cloud, self.count);
        match filter {
            Filter::Search(value) => self.search = value,
            Filter::Cloud(cloud) => self.cloud = cloud,
            Filter::Count(count) => self.count = count,
            Filter::Memory(gb) => self.memory = gb,
            Filter::Available(value) => self.available = value,
            Filter::WithVolume(value) => self.with_volume = value,
            Filter::Auto(value) => self.auto = value,
            Filter::Sort(sort) => self.sort = sort,
        }
        old != (self.cloud, self.count)
    }

    pub(crate) fn matches(&self, snapshot: &Snapshot) -> Vec<(usize, &Offer)> {
        let search = self.search.to_lowercase();
        let mut rows =
            self.offers
                .iter()
                .enumerate()
                .filter(|(_, offer)| {
                    if offer.memory < self.memory
                        || (self.available && offer.location.availability == Stock::None)
                    {
                        return false;
                    }
                    if self.with_volume
                        && !snapshot.volumes.as_ref().is_ok_and(|items| {
                            items.iter().any(|v| v.location == offer.location.id)
                        })
                    {
                        return false;
                    }
                    if search.is_empty() {
                        return true;
                    }
                    let haystack = format!(
                        "{} {} {} {}",
                        offer.name, offer.id, offer.location.id, offer.location.name
                    )
                    .to_lowercase();
                    search
                        .split_whitespace()
                        .all(|word| haystack.contains(word))
                })
                .collect::<Vec<_>>();
        rows.sort_by(|(_, a), (_, b)| {
            match self.sort {
                Sort::Stock => b.location.availability.cmp(&a.location.availability),
                Sort::Price => a.hourly.total_cmp(&b.hourly),
                Sort::Memory => b.memory.cmp(&a.memory),
                Sort::Location => a.location.id.cmp(&b.location.id),
                Sort::Model => a.name.cmp(&b.name),
            }
            .then_with(|| a.hourly.total_cmp(&b.hourly))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.location.id.cmp(&b.location.id))
        });
        rows
    }
}
