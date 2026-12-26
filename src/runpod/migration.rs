//! Re-provision a stopped GPU pod using the same network volumes. There is no
//! public Runpod migration endpoint. This module never deletes a source pod.
use super::{
    BASE, Error, Gpu, NetworkMount, Pod, Runpod, Snapshot,
    catalog::{Cloud, Offer, Stock},
    operations::{Action, valid_id},
    start::{self, Failure},
};
use serde::Deserialize;
use serde_json::{Value, json};

/// The non-secret resource identity the user reviewed. Keep it fixed across retries.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub source: String,
    pub location: String,
    pub gpu: Gpu,
    pub cloud: Cloud,
    pub mounts: Vec<NetworkMount>,
    pub max_hourly: f64,
    name: String,
    started_at: Option<String>,
}

impl Plan {
    pub fn from_pod(pod: &Pod) -> Option<Self> {
        let mounts = pod.mounts.as_ref()?;
        if !matches!(pod.status.as_str(), "EXITED" | "ERROR")
            || !pod.permits(Action::Start)
            || pod.locked
            || !valid_id(&pod.id)
            || mounts.persistent.is_some()
            || !mounts.external.is_empty()
            || !mounts.global.is_empty()
            || mounts.network.is_empty()
            || pod.cost <= 0.
        {
            return None;
        }
        let cloud = match pod.cloud.as_deref()? {
            "SECURE" => Cloud::Secure,
            "COMMUNITY" => Cloud::Community,
            _ => return None,
        };
        Some(Self {
            source: pod.id.clone(),
            name: pod.name.clone(),
            location: pod.location.clone().filter(|v| !v.is_empty())?,
            gpu: pod.gpu.clone()?,
            cloud,
            mounts: mounts.network.clone(),
            max_hourly: pod.cost,
            started_at: pod.started_at.clone(),
        })
    }

    pub fn available(pod: &Pod, data: &Snapshot) -> Option<Self> {
        let plan = Self::from_pod(pod)?;
        let volumes = data.volumes.as_ref().ok()?;
        let pods = data.pods.as_ref().ok()?;
        let safe = plan.mounts.iter().all(|m| {
            volumes
                .iter()
                .any(|v| v.id == m.volume_id && v.location == plan.location)
        }) && plan.exclusive(pods);
        safe.then_some(plan)
    }

    fn exclusive(&self, pods: &[Pod]) -> bool {
        !pods.iter().any(|pod| {
            pod.id != self.source
                && !matches!(pod.status.as_str(), "EXITED" | "TERMINATED")
                && self.mounts.iter().any(|m| pod.uses_volume(&m.volume_id))
        })
    }

    fn matches(&self, offer: &Offer) -> bool {
        offer.id == self.gpu.id
            && offer.count == self.gpu.count
            && offer.cloud == self.cloud
            && offer.location.id == self.location
            && offer.location.availability != Stock::None
    }

    fn destination(&self, offers: &[Offer]) -> Option<Outcome> {
        match offers.iter().find(|offer| self.matches(offer)) {
            None => Some(Outcome::NoStock),
            Some(offer) if offer.hourly > self.max_hourly + 0.00001 => {
                Some(Outcome::AboveLimit(offer.hourly))
            }
            Some(_) => None,
        }
    }

    pub fn with_volume(&self, location: &str, volume: &str) -> Option<Self> {
        if location.is_empty() || !valid_id(volume) {
            return None;
        }
        let mut plan = self.clone();
        for mount in &mut plan.mounts {
            mount.volume_id = volume.to_owned();
        }
        plan.location = location.to_owned();
        Some(plan)
    }

    fn idempotency_key(&self, offer: &Offer, mounts: &[NetworkMount]) -> String {
        let mut hash: u64 = 0xcbf29ce484222325;
        for byte in self
            .started_at
            .as_deref()
            .unwrap_or("initial")
            .bytes()
            .chain(offer.id.bytes())
            .chain(offer.location.id.bytes())
            .chain(mounts.iter().flat_map(|m| m.volume_id.bytes()))
        {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        format!("cockpit-move-{}-{hash:016x}", self.source)
    }
}

// Fetch container settings only in the API layer, immediately before POST.
// In particular, never derive Debug or put `env` in a message or a log.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    #[serde(flatten)]
    pod: Pod,
    image: String,
    args: String,
    disk: u32,
    ports: Vec<String>,
    env: Value,
    registry: Option<String>,
    cuda_version: Option<String>,
    global_networking: Value,
    restarts: Value,
    cluster: Option<serde::de::IgnoredAny>,
    stop_at: Option<String>,
}

impl Source {
    fn request(self, plan: &Plan, offer: &Offer, mounts: &[NetworkMount]) -> Result<Value, Error> {
        if Plan::from_pod(&self.pod).as_ref() != Some(plan)
            || self.cluster.is_some()
            || self.stop_at.is_some()
            || mounts.len() != plan.mounts.len()
            || mounts
                .iter()
                .zip(&plan.mounts)
                .any(|(dst, src)| dst.path != src.path || !valid_id(&dst.volume_id))
            || offer.location.id.is_empty()
            || offer.location.availability == Stock::None
        {
            return Err(Error::Conflict);
        }
        let mut body = json!({
            "name":format!("{}-migrated",plan.name),
            "image":self.image, "args":self.args,"disk":self.disk,"ports":self.ports,
            "gpu":{"id":offer.id,"count":offer.count},
            "cloud":offer.cloud.code(),"dataCenterIds":[offer.location.id],
            "mounts":{"network":mounts},
            "globalNetworking":self.global_networking["enabled"].as_bool().unwrap_or(false),
        });
        if let Some(registry) = self.registry {
            body["registry"] = Value::String(registry);
        }
        if let Some(version) = self.cuda_version.filter(|s| !s.is_empty()) {
            body["gpu"]["minCudaVersion"] = Value::String(version);
        }
        if let Some(settings) = self.restarts.as_object() {
            for key in ["policy", "max", "terminateOnExit"] {
                if let Some(value) = settings.get(key).filter(|v| !v.is_null()) {
                    body["restarts"][key] = value.clone();
                }
            }
        }
        body["env"] = self.env;
        Ok(body)
    }
}

pub enum Outcome {
    NoStock,
    AboveLimit(f64),
    Created(Box<Pod>),
}

impl Runpod {
    pub async fn migrate(&self, plan: &Plan) -> Result<Outcome, Failure> {
        if !valid_id(&plan.source) {
            return Err(Error::InvalidResponse.into());
        }
        let offers = self.offers(plan.cloud, plan.gpu.count).await?;
        if let Some(reason) = plan.destination(&offers) {
            return Ok(reason);
        }
        let offer = offers
            .iter()
            .find(|offer| plan.matches(offer))
            .ok_or(Error::InvalidResponse)?;
        self.create_replacement(plan, offer, &plan.mounts).await
    }

    /// Provision a replacement at a user-chosen GPU/site. `mounts` point at the
    /// destination network volume(s) at the same paths as the source mounts.
    pub async fn migrate_to(
        &self,
        plan: &Plan,
        chosen: &Offer,
        mounts: &[NetworkMount],
    ) -> Result<Outcome, Failure> {
        let offers = self.offers(plan.cloud, plan.gpu.count).await?;
        let Some(offer) = offers.iter().find(|o| {
            o.id == chosen.id
                && o.cloud == chosen.cloud
                && o.count == chosen.count
                && o.location.id == chosen.location.id
        }) else {
            return Ok(Outcome::NoStock);
        };
        if offer.location.availability == Stock::None {
            return Ok(Outcome::NoStock);
        }
        if offer.hourly > chosen.hourly + 0.00001 {
            return Ok(Outcome::AboveLimit(offer.hourly));
        }
        self.create_replacement(plan, offer, mounts).await
    }

    async fn create_replacement(
        &self,
        plan: &Plan,
        offer: &Offer,
        mounts: &[NetworkMount],
    ) -> Result<Outcome, Failure> {
        let pods = self.list::<Pod>("pods?includeClusterPods=true").await?;
        if !plan.exclusive(&pods) {
            return Err(Error::Conflict.into());
        }
        let source: Source = self.get(&format!("pods/{}", plan.source), None).await?;
        let body = source.request(plan, offer, mounts)?;
        let response = self
            .http
            .post(format!("{BASE}/pods"))
            .bearer_auth(self.key.expose())
            .header("Idempotency-Key", plan.idempotency_key(offer, mounts))
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|_| Error::UnknownOutcome)?;
        let status = response.status();
        if status.is_server_error() {
            return Err(Error::UnknownOutcome.into());
        }
        let bytes = response.bytes().await.map_err(|_| Error::UnknownOutcome)?;
        if !status.is_success() {
            // Validation errors for a create may echo container settings. Only
            // use their classification; never send their contents to the UI.
            if matches!(
                start::refusal(status, &bytes, self.key.expose()),
                Failure::Refused { capacity: true, .. }
            ) {
                return Ok(Outcome::NoStock);
            }
            super::check_status(status)?;
        }
        let replacement: Pod = serde_json::from_slice(&bytes).map_err(|_| Error::UnknownOutcome)?;
        if replacement.id == plan.source
            || !valid_id(&replacement.id)
            || replacement.gpu.as_ref()
                != Some(&Gpu {
                    id: offer.id.clone(),
                    count: offer.count,
                })
            || replacement
                .location
                .as_ref()
                .is_some_and(|location| location != &offer.location.id)
            || !replacement
                .mounts
                .as_ref()
                .is_some_and(|m| mounts.iter().all(|v| m.network.contains(v)))
        {
            return Err(Error::UnknownOutcome.into());
        }
        Ok(Outcome::Created(Box::new(replacement)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runpod::catalog::Location;

    fn sample_offer(plan: &Plan) -> Offer {
        Offer {
            id: plan.gpu.id.clone(),
            name: plan.gpu.id.clone(),
            memory: 80,
            count: plan.gpu.count,
            cloud: plan.cloud,
            hourly: plan.max_hourly,
            location: Location {
                id: plan.location.clone(),
                name: plan.location.clone(),
                availability: Stock::High,
            },
        }
    }

    fn source() -> Source {
        serde_json::from_value(json!({
            "id":"source-1", "name":"training", "startedAt":"2026-12-25T11:00:00Z",
            "status":"EXITED", "actions":["start","terminate"], "cloud":"SECURE",
            "gpu":{"id":"A100","count":2}, "dataCenterId":"EU-RO-1", "cost":2.5,
            "mounts":{"network":[{"volumeId":"vol1","path":"/workspace"},{"volumeId":"vol2","path":"/models"}]},
            "image":"example/app:1", "args":"--port 8080", "ports":["8080/http"], "disk":30,
            "env":{"TEST":"fixture-value"}, "registry":null, "cudaVersion":"12.8",
            "globalNetworking":{"enabled":false},"restarts":{"policy":"ALWAYS","count":3,"lastExitCode":0,"terminateOnExit":false}
        })).unwrap()
    }

    #[test]
    fn request_reuses_all_mounts_and_only_writable_configuration() {
        let source = source();
        let plan = Plan::from_pod(&source.pod).unwrap();
        let offer = sample_offer(&plan);
        assert!(!format!("{plan:?}").contains("fixture-value"));
        let body = source.request(&plan, &offer, &plan.mounts).unwrap();
        assert_eq!(
            body["mounts"]["network"][1],
            json!({"volumeId":"vol2","path":"/models"})
        );
        assert_eq!(body["dataCenterIds"], json!(["EU-RO-1"]));
        assert_eq!(body["env"]["TEST"], "fixture-value");
        assert_eq!(body["gpu"]["count"], 2);
        assert!(body.get("id").is_none());
        assert!(body["restarts"].get("count").is_none());
    }

    #[test]
    fn cross_site_request_uses_new_gpu_and_replacement_volume_at_same_path() {
        let src = source();
        let plan = Plan::from_pod(&src.pod).unwrap();
        let mut offer = sample_offer(&plan);
        offer.id = "RTX 5090".into();
        offer.location.id = "US-KS-2".into();
        let mut mounts = plan.mounts.clone();
        mounts[0].volume_id = "new-a".into();
        mounts[1].volume_id = "new-b".into();
        let body = src.request(&plan, &offer, &mounts).unwrap();
        assert_eq!(body["gpu"]["id"], "RTX 5090");
        assert_eq!(body["dataCenterIds"], json!(["US-KS-2"]));
        assert_eq!(
            body["mounts"]["network"][0],
            json!({"volumeId":"new-a","path":"/workspace"})
        );
        assert_eq!(
            body["mounts"]["network"][1],
            json!({"volumeId":"new-b","path":"/models"})
        );
        let mut bad = mounts.clone();
        bad[0].path = "/other".into();
        assert_eq!(source().request(&plan, &offer, &bad), Err(Error::Conflict));
    }

    #[test]
    fn origin_must_still_be_stopped_and_not_have_local_storage() {
        let mut current = source();
        let plan = Plan::from_pod(&current.pod).unwrap();
        let offer = sample_offer(&plan);
        let mut other = current.pod.clone();
        other.id = "other".into();
        other.status = "RUNNING".into();
        assert!(!plan.exclusive(&[other]));
        current.pod.status = "RUNNING".into();
        assert_eq!(
            current.request(&plan, &offer, &plan.mounts),
            Err(Error::Conflict)
        );
        let mut local = source();
        local.pod.mounts = Some(
            serde_json::from_value(json!({"persistent":{"size":20,"path":"/workspace"}})).unwrap(),
        );
        assert!(Plan::from_pod(&local.pod).is_none());
    }

    #[test]
    fn capacity_on_a_different_site_or_a_more_expensive_machine_is_not_selected() {
        let plan = Plan::from_pod(&source().pod).unwrap();
        let mut offer = Offer {
            id: "A100".into(),
            name: "A100".into(),
            count: 2,
            cloud: Cloud::Secure,
            memory: 80,
            hourly: 2.5,
            location: Location {
                id: "EU-CZ-1".into(),
                name: "test".into(),
                availability: Stock::High,
            },
        };
        assert!(matches!(
            plan.destination(&[offer.clone()]),
            Some(Outcome::NoStock)
        ));
        offer.location.id = plan.location.clone();
        assert!(plan.destination(&[offer.clone()]).is_none());
        offer.hourly = 3.;
        assert!(matches!(
            plan.destination(&[offer]),
            Some(Outcome::AboveLimit(_))
        ));
    }
}
