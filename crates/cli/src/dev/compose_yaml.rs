//! Emit an equivalent docker-compose.yml from a [`HarnessSpec`].
//! Power users pipe this into `docker compose up -f -` for ad-hoc
//! debugging when the bollard orchestrator is broken.

use std::collections::BTreeMap;

use serde::Serialize;

use super::spec::{HarnessSpec, ReadinessSignal};

#[derive(Debug, Serialize)]
struct ComposeFile {
    services: BTreeMap<String, ComposeService>,
    networks: BTreeMap<String, ComposeNetwork>,
}

#[derive(Debug, Serialize)]
struct ComposeService {
    container_name: String,
    image: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    command: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ports: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    environment: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    healthcheck: Option<ComposeHealthcheck>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    depends_on: BTreeMap<String, ComposeDependency>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    networks: BTreeMap<String, ComposeServiceNetwork>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    labels: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
struct ComposeHealthcheck {
    test: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ComposeDependency {
    condition: String,
}

#[derive(Debug, Serialize)]
struct ComposeNetwork {
    name: String,
    driver: String,
}

#[derive(Debug, Serialize)]
struct ComposeServiceNetwork {
    aliases: Vec<String>,
}

/// Render `spec` to a YAML string compatible with `docker compose`
/// (compose-spec v3-ish).
pub fn render(spec: &HarnessSpec) -> Result<String, serde_yaml::Error> {
    let mut services = BTreeMap::new();
    for svc in &spec.services {
        let environment: BTreeMap<String, String> = svc.env.iter().cloned().collect();
        let ports: Vec<String> = svc
            .ports
            .iter()
            .map(|p| format!("127.0.0.1:{}:{}", p.host, p.container))
            .collect();
        let depends_on: BTreeMap<String, ComposeDependency> = svc
            .depends_on
            .iter()
            .map(|dep| {
                (
                    spec.service(dep)
                        .map(|s| s.container_name.clone())
                        .unwrap_or_else(|| (*dep).to_owned()),
                    ComposeDependency {
                        condition: "service_started".to_owned(),
                    },
                )
            })
            .collect();
        let healthcheck = match &svc.readiness {
            ReadinessSignal::HttpHealth(url) => Some(ComposeHealthcheck {
                test: vec![
                    "CMD".to_owned(),
                    "curl".to_owned(),
                    "-f".to_owned(),
                    url.clone(),
                ],
            }),
            // Log-pattern readiness has no compose-spec analogue;
            // omit the healthcheck so compose users can still bring
            // services up and observe logs themselves.
            ReadinessSignal::LogPattern(_) => None,
        };
        let networks: BTreeMap<String, ComposeServiceNetwork> = [(
            spec.docker_network.clone(),
            ComposeServiceNetwork {
                aliases: vec![svc.key.to_owned()],
            },
        )]
        .into_iter()
        .collect();
        let labels: BTreeMap<String, String> = [(
            "moonproof.chain.network_id".to_owned(),
            spec.network_id.clone(),
        )]
        .into_iter()
        .collect();
        services.insert(
            svc.container_name.clone(),
            ComposeService {
                container_name: svc.container_name.clone(),
                image: svc.image_ref.clone(),
                command: svc.command.clone(),
                ports,
                environment,
                healthcheck,
                depends_on,
                networks,
                labels,
            },
        );
    }
    let networks: BTreeMap<String, ComposeNetwork> = [(
        spec.docker_network.clone(),
        ComposeNetwork {
            name: spec.docker_network.clone(),
            driver: "bridge".to_owned(),
        },
    )]
    .into_iter()
    .collect();
    serde_yaml::to_string(&ComposeFile { services, networks })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dev::spec::default_spec;

    #[test]
    fn render_emits_three_services_in_yaml() {
        let yaml = render(&default_spec()).unwrap();
        assert!(yaml.contains("midnight-node:"));
        assert!(yaml.contains("midnight-indexer:"));
        assert!(yaml.contains("midnight-proof-server:"));
    }

    #[test]
    fn render_includes_loopback_port_mapping() {
        let yaml = render(&default_spec()).unwrap();
        assert!(yaml.contains("127.0.0.1:9944:9944"));
        assert!(yaml.contains("127.0.0.1:8088:8088"));
        assert!(yaml.contains("127.0.0.1:6300:6300"));
    }

    #[test]
    fn render_emits_curl_healthcheck_for_node() {
        let yaml = render(&default_spec()).unwrap();
        assert!(yaml.contains("9944/health"));
        assert!(yaml.contains("curl"));
    }

    #[test]
    fn render_includes_indexer_dependency_on_node() {
        let yaml = render(&default_spec()).unwrap();
        assert!(yaml.contains("midnight-node:"));
        assert!(yaml.contains("service_started"));
    }

    #[test]
    fn render_attaches_each_service_to_docker_network_with_alias() {
        let yaml = render(&default_spec()).unwrap();
        assert!(yaml.contains("moonproof-harness:"));
        // Service-level network alias for hostname resolution.
        assert!(yaml.contains("- node"));
        assert!(yaml.contains("- indexer"));
        assert!(yaml.contains("- proof-server"));
    }

    #[test]
    fn render_includes_chain_network_id_label() {
        let yaml = render(&default_spec()).unwrap();
        assert!(yaml.contains("moonproof.chain.network_id"));
        assert!(yaml.contains("undeployed"));
    }

    #[test]
    fn render_round_trips_via_serde_yaml() {
        let yaml = render(&default_spec()).unwrap();
        let _back: serde_yaml::Value =
            serde_yaml::from_str(&yaml).expect("rendered yaml must round-trip");
    }
}
