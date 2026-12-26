//! Copy a network volume between Runpod datacenters using its S3-compatible API.
//! Files are streamed; no secrets are stored in the progress or error values.
use crate::vault::Secret;
use futures_util::StreamExt;
use object_store::{
    ClientOptions, ObjectStore, PutMode, PutOptions, PutPayload, WriteMultipart,
    aws::AmazonS3Builder, path::Path as ObjectPath,
};
use sha2::{Digest, Sha256};
use std::{
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const ENDPOINTS: &[(&str, &str)] = &[
    ("EU-CZ-1", "https://s3api-eu-cz-1.runpod.io"),
    ("EU-RO-1", "https://s3api-eu-ro-1.runpod.io"),
    ("EUR-IS-1", "https://s3api-eur-is-1.runpod.io"),
    ("EUR-NO-1", "https://s3api-eur-no-1.runpod.io"),
    ("US-CA-2", "https://s3api-us-ca-2.runpod.io"),
    ("US-GA-2", "https://s3api-us-ga-2.runpod.io"),
    ("US-IL-1", "https://s3api-us-il-1.runpod.io"),
    ("US-KS-2", "https://s3api-us-ks-2.runpod.io"),
    ("US-MD-1", "https://s3api-us-md-1.runpod.io"),
    ("US-MO-1", "https://s3api-us-mo-1.runpod.io"),
    ("US-MO-2", "https://s3api-us-mo-2.runpod.io"),
    ("US-NC-1", "https://s3api-us-nc-1.runpod.io"),
    ("US-NC-2", "https://s3api-us-nc-2.runpod.io"),
    ("US-NE-1", "https://s3api-us-ne-1.runpod.io"),
    ("US-WA-1", "https://s3api-us-wa-1.runpod.io"),
];

pub fn endpoint(datacenter: &str) -> Option<&'static str> {
    ENDPOINTS
        .iter()
        .find(|(dc, _)| *dc == datacenter)
        .map(|(_, url)| *url)
}

pub fn s3_supported(datacenter: &str) -> bool {
    endpoint(datacenter).is_some()
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransferError {
    Config,
    Auth,
    Network,
    Conflict,
    Cancelled,
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Config => "S3 transfer is not configured",
            Self::Auth => "S3 credentials were rejected",
            Self::Network => "S3 transfer failed; destination retained",
            Self::Conflict => "Destination contains different data",
            Self::Cancelled => "Transfer cancelled; destination retained",
        })
    }
}

#[derive(Clone, Default)]
pub struct Progress {
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
    pub verifying: bool,
}

pub type SharedProgress = Arc<Mutex<Progress>>;

fn store(
    datacenter: &str,
    volume: &str,
    account: &str,
    secret: &Secret,
) -> Result<AmazonS3, TransferError> {
    let endpoint = endpoint(datacenter).ok_or(TransferError::Config)?;
    if !valid_id(volume) || account.is_empty() || secret.expose().is_empty() {
        return Err(TransferError::Config);
    }
    let options = ClientOptions::new().with_timeout(Duration::from_secs(300));
    AmazonS3Builder::new()
        .with_endpoint(endpoint)
        .with_bucket_name(volume)
        .with_region(datacenter)
        .with_access_key_id(account)
        .with_secret_access_key(secret.expose())
        .with_allow_http(false)
        .with_virtual_hosted_style_request(false)
        .with_client_options(options)
        .build()
        .map_err(|_| TransferError::Config)
}

type AmazonS3 = object_store::aws::AmazonS3;

fn map_error(error: object_store::Error) -> TransferError {
    use object_store::Error as E;
    match error {
        E::Unauthenticated { .. } | E::PermissionDenied { .. } | E::NotImplemented => {
            TransferError::Auth
        }
        E::AlreadyExists { .. } | E::Precondition { .. } => TransferError::Conflict,
        _ => TransferError::Network,
    }
}

/// Copy all objects from one volume to another, verifying each file. Existing
/// objects with the same size and ETag are skipped; differing objects abort
/// the transfer rather than being overwritten.
pub async fn copy_volume(
    account: String,
    secret: Secret,
    source: (String, String),
    destination: (String, String),
    progress: SharedProgress,
    cancel: Arc<AtomicBool>,
) -> Result<Progress, TransferError> {
    let (src_dc, src_volume) = source;
    let (dst_dc, dst_volume) = destination;
    let src = store(&src_dc, &src_volume, &account, &secret)?;
    let dst = store(&dst_dc, &dst_volume, &account, &secret)?;
    copy_between(
        &src,
        &dst,
        8 * 1024 * 1024,
        16 * 1024 * 1024,
        &progress,
        &cancel,
    )
    .await
}

async fn copy_between(
    src: &dyn ObjectStore,
    dst: &dyn ObjectStore,
    small_limit: usize,
    chunk_size: usize,
    progress: &SharedProgress,
    cancel: &AtomicBool,
) -> Result<Progress, TransferError> {
    let mut objects = Vec::new();
    let mut listing = src.list(None);
    while let Some(item) = listing.next().await {
        let meta = item.map_err(map_error)?;
        if !meta
            .location
            .parts()
            .any(|part| part.as_ref() == ".s3compat_uploads")
        {
            objects.push(meta);
        }
    }
    if !cancel.load(Ordering::Relaxed) {
        let mut state = progress.lock().map_err(|_| TransferError::Network)?;
        *state = Progress {
            files_total: objects.len(),
            bytes_total: objects.iter().map(|m| m.size).sum(),
            ..Default::default()
        };
    }
    let mut done = 0usize;
    for meta in &objects {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        let path = &meta.location;
        match dst.head(path).await {
            Ok(head) => {
                let same =
                    head.size == meta.size && head.e_tag.is_some() && head.e_tag == meta.e_tag;
                if !same {
                    return Err(TransferError::Conflict);
                }
                done += 1;
                let mut state = progress.lock().map_err(|_| TransferError::Network)?;
                state.files_done = done;
                state.bytes_done = state.bytes_done.saturating_add(meta.size);
                continue;
            }
            Err(object_store::Error::NotFound { .. }) => {}
            Err(error) => return Err(map_error(error)),
        }
        {
            let mut state = progress.lock().map_err(|_| TransferError::Network)?;
            state.current = path.to_string();
            state.verifying = false;
        }
        let fetched = src.get(path).await.map_err(map_error)?;
        let mut stream = match fetched.payload {
            object_store::GetResultPayload::Stream(stream) => stream,
            #[allow(unreachable_patterns)]
            _ => return Err(TransferError::Network),
        };
        let mut hasher = Sha256::new();
        if meta.size <= small_limit as u64 {
            let mut bytes = Vec::with_capacity(meta.size as usize);
            while let Some(chunk) = stream.next().await {
                if cancel.load(Ordering::Relaxed) {
                    return Err(TransferError::Cancelled);
                }
                let chunk = chunk.map_err(map_error)?;
                hasher.update(&chunk);
                bytes.extend_from_slice(&chunk);
            }
            if bytes.len() as u64 != meta.size {
                return Err(TransferError::Network);
            }
            let result = dst
                .put_opts(
                    path,
                    PutPayload::from_bytes(bytes.into()),
                    PutOptions {
                        mode: PutMode::Create,
                        ..Default::default()
                    },
                )
                .await
                .map_err(map_error)?;
            if result.e_tag != fetched.meta.e_tag {
                verify(dst, path, &hasher.finalize(), progress, cancel).await?;
            }
        } else {
            let upload = dst.put_multipart(path).await.map_err(map_error)?;
            let mut writer = WriteMultipart::new_with_chunk_size(upload, chunk_size);
            loop {
                if cancel.load(Ordering::Relaxed) {
                    let _ = writer.abort().await;
                    return Err(TransferError::Cancelled);
                }
                writer
                    .wait_for_capacity(2)
                    .await
                    .map_err(|_| TransferError::Network)?;
                match stream.next().await {
                    Some(Ok(data)) => {
                        hasher.update(&data);
                        writer.write(&data);
                        let mut state = progress.lock().map_err(|_| TransferError::Network)?;
                        state.bytes_done = state.bytes_done.saturating_add(data.len() as u64);
                    }
                    Some(Err(error)) => {
                        let _ = writer.abort().await;
                        return Err(map_error(error));
                    }
                    None => break,
                }
            }
            let result = writer.finish().await.map_err(map_error)?;
            let head = dst.head(path).await.map_err(map_error)?;
            if head.size != meta.size {
                return Err(TransferError::Network);
            }
            if result.e_tag.is_none() || result.e_tag != fetched.meta.e_tag {
                verify(dst, path, &hasher.finalize(), progress, cancel).await?;
            }
        }
        done += 1;
        let mut state = progress.lock().map_err(|_| TransferError::Network)?;
        state.files_done = done;
    }
    Ok(progress.lock().map_err(|_| TransferError::Network)?.clone())
}

async fn verify(
    dst: &dyn ObjectStore,
    path: &ObjectPath,
    expected: &[u8],
    progress: &SharedProgress,
    cancel: &AtomicBool,
) -> Result<(), TransferError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(TransferError::Cancelled);
    }
    if let Ok(mut state) = progress.lock() {
        state.verifying = true;
    }
    let fetched = dst.get(path).await.map_err(map_error)?;
    let mut stream = match fetched.payload {
        object_store::GetResultPayload::Stream(stream) => stream,
        #[allow(unreachable_patterns)]
        _ => return Err(TransferError::Network),
    };
    let mut hasher = Sha256::new();
    while let Some(chunk) = stream.next().await {
        if cancel.load(Ordering::Relaxed) {
            return Err(TransferError::Cancelled);
        }
        hasher.update(&chunk.map_err(map_error)?);
    }
    if hasher.finalize().as_slice() != expected {
        return Err(TransferError::Network);
    }
    if let Ok(mut state) = progress.lock() {
        state.verifying = false;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use object_store::memory::InMemory;

    #[tokio::test(flavor = "current_thread")]
    async fn transfers_skip_verified_files_and_refuse_to_overwrite_foreign_data() {
        let src = InMemory::new();
        let dst = InMemory::new();
        let progress: SharedProgress = Default::default();
        let cancel = AtomicBool::new(false);
        src.put(
            &ObjectPath::from("models/weights.bin"),
            PutPayload::from_bytes(vec![7u8; 64].into()),
        )
        .await
        .unwrap();
        src.put(
            &ObjectPath::from("new.bin"),
            PutPayload::from_bytes(vec![9u8; 64].into()),
        )
        .await
        .unwrap();
        src.put(
            &ObjectPath::from(".s3compat_uploads/part"),
            PutPayload::from_static(b"x"),
        )
        .await
        .unwrap();
        let first = copy_between(&src, &dst, 48, 16, &progress, &cancel)
            .await
            .unwrap();
        assert_eq!(first.files_done, 2);
        assert_eq!(first.files_total, 2);
        assert!(
            dst.head(&ObjectPath::from(".s3compat_uploads/part"))
                .await
                .is_err()
        );
        // Resume: the same sizes and ETags are skipped, and new files copied.
        src.put(
            &ObjectPath::from("more.bin"),
            PutPayload::from_bytes(vec![8u8; 20].into()),
        )
        .await
        .unwrap();
        let second = copy_between(&src, &dst, 48, 16, &progress, &cancel)
            .await
            .unwrap();
        assert_eq!(second.files_done, 3);
        // A different existing object is never overwritten.
        dst.put(
            &ObjectPath::from("new.bin"),
            PutPayload::from_static(b"changed"),
        )
        .await
        .unwrap();
        assert_eq!(
            copy_between(&src, &dst, 48, 16, &progress, &cancel)
                .await
                .err(),
            Some(TransferError::Conflict)
        );
        let head = dst.head(&ObjectPath::from("new.bin")).await.unwrap();
        assert_eq!(head.size, 7);
    }

    #[test]
    fn only_documented_https_endpoints_are_accepted() {
        assert!(s3_supported("EU-CZ-1"));
        assert!(!s3_supported("evil.example"));
        assert!(endpoint("US-KS-2").unwrap().starts_with("https://s3api-"));
    }
}
