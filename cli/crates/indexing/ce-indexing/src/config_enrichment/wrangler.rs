//! Layer 4 Cloudflare Wrangler binding enrichment (`d1_databases`, `kv_namespaces`, `r2_buckets`,
//! `durable_objects`, `queues`, `vars`, and external `services`).
//!
//! Reuses the unified `crate::projects::cloudflare::parse_wrangler_manifest` parser so TOML and
//! JSON/JSONC manifests are parsed identically across Layer 2 and Layer 4, and skips emitting
//! `ExternalService` when a `[[services]]` target resolves to a local Cloudflare Worker project.

use crate::projects::cloudflare::parse_wrangler_manifest;
use crate::projects::ProjectIndex;

use super::*;

pub(super) fn process_wrangler_manifest(
    content: &str,
    rel_path: &str,
    file_id: &str,
    owner: &OwnerIds,
    project_index: &ProjectIndex,
    emitter: &mut ConfigEmitter<'_>,
) {
    let Some(manifest) = parse_wrangler_manifest(rel_path, content) else {
        return;
    };

    // [[services]] -> ExternalService only when the target Worker is NOT in this workspace
    // (internal Worker-to-Worker edges are emitted by Layer 2 `projects::cloudflare`).
    for svc in &manifest.services {
        let binding = svc.binding.as_deref();
        let service = svc.service.as_deref();
        if let Some(svc_name) = service
            && project_index.has_worker_name(svc_name)
        {
            continue;
        }
        if let Some(name) = binding.or(service) {
            emitter.emit_external_service(
                name,
                None,
                Some("cloudflare-service-binding"),
                "wrangler:services",
                rel_path,
                file_id,
                owner,
                service,
            );
        }
    }

    // [[d1_databases]] -> Database
    for d1 in &manifest.d1_databases {
        if let Some(name) = d1.database_name.as_deref().or(d1.binding.as_deref()) {
            emitter.emit_database(
                "D1",
                "relational",
                name,
                "wrangler:d1_databases",
                rel_path,
                file_id,
                owner,
            );
        }
    }

    // [[kv_namespaces]] -> CloudResource
    for kv in &manifest.kv_namespaces {
        let binding = kv.binding.as_deref();
        if let Some(name) = binding.or(kv.title.as_deref()) {
            emitter.emit_cloud_resource(
                "cloudflare",
                "kv_namespace",
                name,
                binding,
                rel_path,
                file_id,
                owner,
            );
        }
    }

    // [[r2_buckets]] -> CloudResource
    for r2 in &manifest.r2_buckets {
        let binding = r2.binding.as_deref();
        if let Some(name) = r2.bucket_name.as_deref().or(binding) {
            emitter.emit_cloud_resource(
                "cloudflare",
                "r2_bucket",
                name,
                binding,
                rel_path,
                file_id,
                owner,
            );
        }
    }

    // [[durable_objects.bindings]] -> CloudResource
    for dob in &manifest.durable_objects {
        if let Some(name) = dob.name.as_deref().or(dob.class_name.as_deref()) {
            emitter.emit_cloud_resource(
                "cloudflare",
                "durable_object",
                name,
                Some(name),
                rel_path,
                file_id,
                owner,
            );
        }
    }

    // [[queues.producers]] & [[queues.consumers]] -> Topic
    for prod in &manifest.queue_producers {
        if let Some(qname) = prod.queue.as_deref().or(prod.binding.as_deref()) {
            emitter.emit_topic(
                "cloudflare-queues",
                qname,
                RelationshipKind::Publishes,
                "wrangler:queues.producers",
                rel_path,
                file_id,
                owner,
            );
        }
    }
    for qname in &manifest.queue_consumers {
        emitter.emit_topic(
            "cloudflare-queues",
            qname,
            RelationshipKind::Consumes,
            "wrangler:queues.consumers",
            rel_path,
            file_id,
            owner,
        );
    }

    // [vars] -> feed through standard KV enrichment
    if !manifest.vars.is_empty() {
        process_kv_entries(&manifest.vars, rel_path, file_id, owner, emitter);
    }
}
