use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::GraphStore;

use crate::error::Result;
use crate::types::{ServiceDataLineage, ServiceDependencies, ServiceSurface};

const SERVICE_KINDS: &[NodeKind] = &[
    NodeKind::Project,
    NodeKind::Service,
    NodeKind::Worker,
    NodeKind::App,
    NodeKind::Library,
    NodeKind::CliTool,
];

/// Fast deterministic graph micro-queries ported from `ServiceGraphExplorer.cs`.
pub struct ServiceGraphExplorer<'a> {
    store: &'a GraphStore,
}

impl<'a> ServiceGraphExplorer<'a> {
    pub fn new(store: &'a GraphStore) -> Self {
        Self { store }
    }

    /// Returns endpoints, published topics, and subscribed topics for a named service/project.
    pub fn get_service_surface(&self, service_name: &str) -> Result<ServiceSurface> {
        let endpoints = self.store.query_descendant_names_by_path(
            SERVICE_KINDS,
            service_name,
            NodeKind::Endpoint,
        )?;
        let publishes = self.store.query_neighbor_names(
            SERVICE_KINDS,
            service_name,
            &[RelationshipKind::PublishesTo],
            &[NodeKind::Topic],
            true,
        )?;
        let subscribes = self.store.query_neighbor_names(
            SERVICE_KINDS,
            service_name,
            &[RelationshipKind::SubscribesTo],
            &[NodeKind::Topic],
            true,
        )?;

        Ok(ServiceSurface {
            service: service_name.to_string(),
            endpoints,
            publishes,
            subscribes,
        })
    }

    /// Returns databases and tables accessed by a named service/project.
    pub fn get_data_lineage(&self, service_name: &str) -> Result<ServiceDataLineage> {
        let db_rels = [
            RelationshipKind::UsesDb,
            RelationshipKind::TransitivelyCalls,
        ];
        let tbl_rels = [
            RelationshipKind::Contains,
            RelationshipKind::UsesDb,
            RelationshipKind::AccessesTable,
            RelationshipKind::ReadsFrom,
            RelationshipKind::WritesTo,
        ];

        let databases = self.store.query_neighbor_names(
            SERVICE_KINDS,
            service_name,
            &db_rels,
            &[NodeKind::Database],
            true,
        )?;
        let tables = self.store.query_neighbor_names(
            SERVICE_KINDS,
            service_name,
            &tbl_rels,
            &[NodeKind::Table],
            true,
        )?;

        Ok(ServiceDataLineage {
            service: service_name.to_string(),
            databases,
            tables,
        })
    }

    /// Returns referenced libraries, outbound service calls, and inbound callers for a service.
    pub fn get_service_dependencies(&self, service_name: &str) -> Result<ServiceDependencies> {
        let lib_kinds = [NodeKind::Library, NodeKind::SharedLibrary];
        let referenced_libraries = self
            .store
            .query_neighbor_names(
                SERVICE_KINDS,
                service_name,
                &[RelationshipKind::DependsOn],
                &lib_kinds,
                true,
            )?
            .into_iter()
            .filter(|n| !n.eq_ignore_ascii_case(service_name))
            .collect();

        let calls_services = self
            .store
            .query_neighbor_names(
                SERVICE_KINDS,
                service_name,
                &[RelationshipKind::ServiceCall],
                SERVICE_KINDS,
                true,
            )?
            .into_iter()
            .filter(|n| !n.eq_ignore_ascii_case(service_name))
            .collect();

        let called_by = self
            .store
            .query_neighbor_names(
                SERVICE_KINDS,
                service_name,
                &[RelationshipKind::ServiceCall],
                SERVICE_KINDS,
                false,
            )?
            .into_iter()
            .filter(|n| !n.eq_ignore_ascii_case(service_name))
            .collect();

        Ok(ServiceDependencies {
            service: service_name.to_string(),
            referenced_libraries,
            calls_services,
            called_by,
        })
    }
}
