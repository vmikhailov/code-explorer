    use super::*;

    #[test]
    fn late_bind_external_services_matches_endpoints_by_route_and_method() {
        let caller_id = "ws:fn:src/client.ts:fetchCandidate";
        let ext_get_id = "ws:ext:billing_internal";
        let ext_post_id = "ws:ext:orders_api";
        let ep_get_id = "ws:ep:ats:GET:/api/candidates/:id";
        let ep_post_id = "ws:ep:ats:POST:/api/orders";
        let ep_delete_id = "ws:ep:ats:DELETE:/api/candidates/:id";

        let nodes = vec![
            ExtractedNode::new(caller_id, NodeKind::Function, "fetchCandidate"),
            ExtractedNode::new(ext_get_id, NodeKind::ExternalService, "billing.internal")
                .with_prop("http_method", "GET")
                .with_prop("url", "https://billing.internal/api/candidates/42?include=all"),
            ExtractedNode::new(ext_post_id, NodeKind::ExternalService, "orders.api")
                .with_prop("http_method", "POST")
                .with_prop("url", "${BASE_URL}/api/orders"),
            ExtractedNode::new(ep_get_id, NodeKind::Endpoint, "GET /api/candidates/:id")
                .with_prop("http_method", "GET")
                .with_prop("route", "/api/candidates/:id"),
            ExtractedNode::new(ep_post_id, NodeKind::Endpoint, "POST /api/orders")
                .with_prop("http_method", "POST")
                .with_prop("route", "/api/orders"),
            ExtractedNode::new(
                ep_delete_id,
                NodeKind::Endpoint,
                "DELETE /api/candidates/:id",
            )
            .with_prop("http_method", "DELETE")
            .with_prop("route", "/api/candidates/:id"),
        ];

        let edges = vec![
            ExtractedEdge::new(caller_id, ext_get_id, RelationshipKind::ServiceCall)
                .with_prop("http_method", "GET")
                .with_prop("url", "https://billing.internal/api/candidates/42?include=all")
                .with_prop("line", 15u32),
            ExtractedEdge::new(caller_id, ext_post_id, RelationshipKind::ServiceCall)
                .with_prop("http_method", "POST")
                .with_prop("url", "${BASE_URL}/api/orders")
                .with_prop("line", 22u32),
        ];

        let bound = late_bind_external_services(&nodes, &edges);
        assert_eq!(bound.len(), 4, "expected 4 bound CallsEndpoint edges (caller + extService), got: {bound:?}");
        assert!(bound.iter().any(|e| {
            e.from_id == caller_id
                && e.to_id == ep_get_id
                && e.kind == RelationshipKind::CallsEndpoint
        }));
        assert!(bound.iter().any(|e| {
            e.from_id == ext_get_id
                && e.to_id == ep_get_id
                && e.kind == RelationshipKind::CallsEndpoint
        }));
        assert!(bound.iter().any(|e| {
            e.from_id == caller_id
                && e.to_id == ep_post_id
                && e.kind == RelationshipKind::CallsEndpoint
        }));
        assert!(bound.iter().any(|e| {
            e.from_id == ext_post_id
                && e.to_id == ep_post_id
                && e.kind == RelationshipKind::CallsEndpoint
        }));
        assert!(
            !bound.iter().any(|e| e.to_id == ep_delete_id),
            "GET call must not bind to DELETE endpoint"
        );
    }

    #[test]
    fn resolves_inherited_methods_and_interface_implementors() {
        let base_type = "ws:type:base.ts:BaseCampaign";
        let derived_type = "ws:type:derived.ts:AdCampaign";
        let iface_type = "ws:type:repo.ts:IRepo";
        let impl_type = "ws:type:repo.ts:SqlRepo";
        let base_fn = "ws:fn:base.ts:BaseCampaign.setId";
        let iface_fn = "ws:fn:repo.ts:IRepo.save";
        let impl_fn = "ws:fn:repo.ts:SqlRepo.save";
        let caller_fn = "ws:fn:derived.ts:AdCampaign.run";
        let repo_mem = "ws:mem:derived.ts:AdCampaign.repo";

        let nodes = vec![
            ExtractedNode::new(base_type, NodeKind::Type, "BaseCampaign")
                .with_file_path("base.ts")
                .with_symbol("BaseCampaign")
                .with_prop("type_kind", "class"),
            ExtractedNode::new(derived_type, NodeKind::Type, "AdCampaign")
                .with_file_path("derived.ts")
                .with_symbol("AdCampaign")
                .with_prop("type_kind", "class"),
            ExtractedNode::new(iface_type, NodeKind::Type, "IRepo")
                .with_file_path("repo.ts")
                .with_symbol("IRepo")
                .with_prop("type_kind", "interface"),
            ExtractedNode::new(impl_type, NodeKind::Type, "SqlRepo")
                .with_file_path("repo.ts")
                .with_symbol("SqlRepo")
                .with_prop("type_kind", "class"),
            ExtractedNode::new(base_fn, NodeKind::Function, "setId")
                .with_file_path("base.ts")
                .with_symbol("BaseCampaign.setId"),
            ExtractedNode::new(iface_fn, NodeKind::Function, "save")
                .with_file_path("repo.ts")
                .with_symbol("IRepo.save"),
            ExtractedNode::new(impl_fn, NodeKind::Function, "save")
                .with_file_path("repo.ts")
                .with_symbol("SqlRepo.save"),
            ExtractedNode::new(caller_fn, NodeKind::Function, "run")
                .with_file_path("derived.ts")
                .with_symbol("AdCampaign.run"),
            ExtractedNode::new(repo_mem, NodeKind::Member, "repo")
                .with_file_path("derived.ts")
                .with_symbol("AdCampaign.repo")
                .with_prop("data_type", "IRepo"),
        ];

        let refs = vec![
            UnresolvedRef::new(derived_type, "BaseCampaign", RelationshipKind::InheritsFrom),
            UnresolvedRef::new(impl_type, "IRepo", RelationshipKind::Implements),
            UnresolvedRef::new(caller_fn, "setId", RelationshipKind::Calls).with_qualifier("this"),
            UnresolvedRef::new(caller_fn, "save", RelationshipKind::Calls).with_qualifier("this.repo"),
        ];

        let st = SymbolTable::build(&nodes);
        let (edges, _) = st.resolve_all(&refs);
        assert!(edges.iter().any(|e| e.from_id == caller_fn && e.to_id == base_fn && e.kind == RelationshipKind::Calls));
        assert!(edges.iter().any(|e| e.from_id == caller_fn && e.to_id == iface_fn && e.kind == RelationshipKind::Calls));
        assert!(edges.iter().any(|e| e.from_id == caller_fn && e.to_id == impl_fn && e.kind == RelationshipKind::Calls));
    }

    #[test]
    fn late_bind_external_services_binds_cf_worker_service_binding_to_entrypoint() {
        let caller_id = "ws:fn:workers/gateway/src/index.ts:fetch";
        let ext_id = "ws:ext:auth_service";
        let entry_id = "ws:entry:workers/auth-service/src/index.ts:fetch";

        let nodes = vec![
            ExtractedNode::new(caller_id, NodeKind::Function, "fetch"),
            ExtractedNode::new(ext_id, NodeKind::ExternalService, "AUTH_SERVICE")
                .with_prop("http_method", "FETCH")
                .with_prop("url", ""),
            ExtractedNode::new(entry_id, NodeKind::EntryPoint, "fetch")
                .with_file_path("workers/auth-service/src/index.ts")
                .with_prop("trigger", "fetch"),
        ];

        let edges = vec![ExtractedEdge::new(
            caller_id,
            ext_id,
            RelationshipKind::ServiceCall,
        )
        .with_prop("http_method", "FETCH")];

        let bound = late_bind_external_services(&nodes, &edges);
        assert_eq!(bound.len(), 1);
        assert_eq!(bound[0].from_id, caller_id);
        assert_eq!(bound[0].to_id, entry_id);
        assert_eq!(bound[0].kind, RelationshipKind::CallsEndpoint);
    }
