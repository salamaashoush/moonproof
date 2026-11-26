//! Warm-cache support — `docker commit` the post-funding sandbox
//! state to a tagged image so subsequent runs skip the cold-start
//! work (block production warm-up + alice's dust accrual ~30 s).
//!
//! Flow:
//!
//! 1. First cold cycle: caller starts a stock sandbox, funds alice,
//!    waits for dust accrual, then invokes
//!    [`Sandbox::commit_warm_snapshot`].
//! 2. Second + later sessions: caller derives the same `cache_key`
//!    (deterministic hash of stock image refs + chain config), wires
//!    `SandboxBuilder::try_warm_cache(key)`, gets a sandbox whose
//!    indexer + node containers boot from the warm-tagged images
//!    with the funded chain state already on disk.
//!
//! Tags emitted: `moonproof-warm/<service-key>:<cache_key>`. Stored
//! in Docker's local image cache; `docker image prune` evicts.
//!
//! ## Constraint
//!
//! `docker commit` captures the container's writable filesystem
//! layer, so any state held in tmpfs / `:memory:` is invisible to
//! the snapshot. When warm-cache is enabled, the indexer must be
//! configured for *file-backed* `SQLite` (the default before
//! `SandboxBuilder::with_in_memory_storage`). moonproof-test
//! handles this toggle automatically.

use anyhow::{Context, Result};
use bollard::query_parameters::{
    CommitContainerOptionsBuilder, ListImagesOptionsBuilder,
};
use bollard::Docker;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

use crate::spec::HarnessSpec;

/// Image namespace for warm snapshots — keeps moonproof's tags
/// segregated from user-owned images so `docker image ls` is easy
/// to scan.
pub const WARM_IMAGE_PREFIX: &str = "moonproof-warm";

/// Service keys this module touches. node + indexer hold all the
/// state worth caching (the proof-server is stateless, so we never
/// commit it — and moonproof-test disables it entirely anyway).
pub const WARM_SERVICE_KEYS: &[&str] = &["node", "indexer"];

/// Build the warm tag for a given service + cache key. Two callers
/// passing the same `(service_key, cache_key)` produce the same
/// reference, so `commit` + `start` align on the same image.
pub fn warm_image_ref(service_key: &str, cache_key: &str) -> String {
    format!("{WARM_IMAGE_PREFIX}/{service_key}:{cache_key}")
}

/// Derive a deterministic cache key from the spec's stock image refs
/// + a caller-supplied chain-config marker.
///
/// Hashes `(node.image_ref, indexer.image_ref, marker)` so any of:
/// - node image bump (tag or `@sha256` digest change)
/// - indexer image bump
/// - genesis / chain config tweak (caller bumps the marker)
///
/// invalidates the cache automatically. Returns a 12-char hex prefix
/// (96 bits — collision space well under any plausible cache size).
///
/// Image refs include the tag (or `@sha256:...` digest pin), so a
/// caller who pins via digest gets tight content binding for free.
/// A caller who uses tag-only relies on the tag being stable
/// upstream — if a `:latest`-style tag is used, this can produce
/// stale warm hits. Use `:<version>` or pin a digest.
pub fn derive_cache_key(spec: &HarnessSpec, marker: &str) -> String {
    let mut h = Sha256::new();
    for key in WARM_SERVICE_KEYS {
        if let Some(svc) = spec.service(key) {
            h.update(svc.key.as_bytes());
            h.update(b"\n");
            // Use the original (pre-rename) image ref. Container
            // names get UUID-suffixed per-sandbox; image refs do
            // not, so they're stable across runs.
            h.update(svc.image_ref.as_bytes());
            h.update(b"\n");
        }
    }
    h.update(b"marker=");
    h.update(marker.as_bytes());
    let digest = h.finalize();
    digest[..6]
        .iter()
        .fold(String::with_capacity(12), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

/// True iff every service in [`WARM_SERVICE_KEYS`] has a warm-tagged
/// image present in the local Docker cache for `cache_key`.
/// Single network round-trip via `list_images`.
pub async fn has_warm_images(docker: &Docker, cache_key: &str) -> Result<bool> {
    let opts = ListImagesOptionsBuilder::default().all(false).build();
    let images = docker
        .list_images(Some(opts))
        .await
        .context("listing local docker images for warm-cache lookup")?;
    let want: Vec<String> = WARM_SERVICE_KEYS
        .iter()
        .map(|k| warm_image_ref(k, cache_key))
        .collect();
    let found = images
        .iter()
        .flat_map(|i| i.repo_tags.iter().cloned())
        .collect::<std::collections::HashSet<_>>();
    Ok(want.iter().all(|w| found.contains(w)))
}

/// Commit each running container in [`WARM_SERVICE_KEYS`] to a warm
/// tag. Idempotent — re-committing produces the same tag (Docker
/// just creates a new image with the same name; old layer is
/// orphaned).
pub async fn commit_warm_images(
    docker: &Docker,
    spec: &HarnessSpec,
    cache_key: &str,
) -> Result<()> {
    for key in WARM_SERVICE_KEYS {
        let svc = spec
            .service(key)
            .with_context(|| format!("warm commit: spec missing service `{key}`"))?;
        let warm_ref = warm_image_ref(key, cache_key);
        // CommitContainerOptions repo + tag get joined into the new
        // image reference. Pass the namespace as `repo`, the cache
        // key as `tag`.
        let (repo, tag) = warm_ref
            .split_once(':')
            .map(|(r, t)| (r.to_owned(), t.to_owned()))
            .with_context(|| format!("malformed warm image ref `{warm_ref}`"))?;
        let opts = CommitContainerOptionsBuilder::default()
            .container(&svc.container_name)
            .repo(&repo)
            .tag(&tag)
            .build();
        docker
            .commit_container(opts, bollard::models::ContainerConfig::default())
            .await
            .with_context(|| format!("commit warm snapshot for `{}`", svc.container_name))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{default_spec_with_overrides, ImageOverride, SpecOverrides};

    #[test]
    fn derive_cache_key_is_deterministic_per_marker() {
        let spec = default_spec_with_overrides(&SpecOverrides::default());
        let a = derive_cache_key(&spec, "marker");
        let b = derive_cache_key(&spec, "marker");
        assert_eq!(a, b);
        assert_eq!(a.len(), 12, "12-char hex prefix");
    }

    #[test]
    fn derive_cache_key_differs_across_markers() {
        let spec = default_spec_with_overrides(&SpecOverrides::default());
        assert_ne!(
            derive_cache_key(&spec, "marker-a"),
            derive_cache_key(&spec, "marker-b"),
        );
    }

    #[test]
    fn derive_cache_key_invalidates_on_image_bump() {
        let stock = derive_cache_key(
            &default_spec_with_overrides(&SpecOverrides::default()),
            "marker",
        );
        let bumped = derive_cache_key(
            &default_spec_with_overrides(&SpecOverrides {
                node: Some(ImageOverride {
                    tag: Some("9.9.9-bumped".to_owned()),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            "marker",
        );
        assert_ne!(stock, bumped, "cache key must change when node tag bumps");
    }

    #[test]
    fn warm_image_ref_format_stable() {
        assert_eq!(
            warm_image_ref("indexer", "abc123def456"),
            "moonproof-warm/indexer:abc123def456"
        );
    }
}
