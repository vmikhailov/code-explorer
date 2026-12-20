/**
 * TypeScript Type Definitions for CodeExplorer WebSocket Protocol
 * Canonical source: proto/code_explorer.proto
 */

export type MessageType =
  // Client -> Server
  | 'HANDSHAKE_REQUEST'
  | 'PING_REQUEST'
  | 'GET_VIEW_REQUEST'
  | 'GET_ARCHITECTURE_REQUEST'
  | 'GET_DEPENDENCIES_REQUEST'
  | 'GET_SYMBOL_NEIGHBORHOOD_REQUEST'
  | 'GET_CALL_CHAIN_REQUEST'
  | 'GET_IMPACT_REQUEST'
  | 'EXECUTE_CYPHER_REQUEST'
  | 'TRIGGER_SCAN_REQUEST'
  | 'UPGRADE_SCHEMA_REQUEST'
  | 'GET_ONTOLOGY_LAYERS'
  | 'SET_DOMAIN_OVERRIDE_REQUEST'
  | 'GET_GATES_REQUEST'
  | 'EVALUATE_GATES_REQUEST'
  | 'RATCHET_GATES_REQUEST'
  | 'INIT_GATES_REQUEST'
  | 'SAVE_GATE_REQUEST'
  | 'TEST_GATE_REQUEST'
  // Server -> Client responses
  | 'HANDSHAKE_RESPONSE'
  | 'PONG_RESPONSE'
  | 'GET_VIEW_RESPONSE'
  | 'QUERY_RESPONSE'
  | 'GET_ONTOLOGY_LAYERS_RESPONSE'
  | 'DOMAIN_MUTATION_RESPONSE'
  | 'GET_GATES_RESPONSE'
  | 'EVALUATE_GATES_RESPONSE'
  | 'RATCHET_GATES_RESPONSE'
  | 'INIT_GATES_RESPONSE'
  | 'SAVE_GATE_RESPONSE'
  | 'TEST_GATE_RESPONSE'
  | 'ERROR_RESPONSE'
  // Broadcast events
  | 'GRAPH_PATCH_EVENT'
  | 'SCAN_PROGRESS_EVENT';

// ============================================================================
// Common Graph Models
// ============================================================================

export const PROJECT_KINDS = new Set([
  'Project',
  'Service',
  'App',
  'FrontendApp',
  'Library',
  'SharedLibrary',
  'Worker',
  'CliTool',
]);

export function isProjectKind(kind?: string): boolean {
  return Boolean(kind && PROJECT_KINDS.has(kind));
}

export interface GraphNode {
  id: string;
  kind: string; // 'Project' | 'Service' | 'App' | 'Library' | 'Worker' | 'CliTool' | 'Endpoint' etc.
  name: string;
  displayName?: string;
  domain?: string;
  tier?: number;
  layer?: string;
  category?: string;
  filePath?: string;
  lineStart?: number;
  lineEnd?: number;
  parentId?: string;
  properties?: Record<string, string>;
}

export interface GraphEdge {
  id?: string;
  source: string;
  target: string;
  kind: string; // 'CALLS' | 'DEPENDS_ON' | 'WRITES_TO' | 'READS_FROM' | 'IMPLEMENTS' etc.
  category?: 'library' | 'service_call' | 'database' | 'messaging' | string;
  label?: string;
  lineStyle?: string;
  isTransitive?: boolean;
  isInferred?: boolean;
  properties?: Record<string, string>;
}

export interface GraphMetadata {
  view?: string;
  graphType?: string;
  isClustered?: string;
  selectedProject?: string;
  allProjects?: string;
  projectPaths?: string;
  layers?: string;
  tiers?: string;
  hasIntents?: string;
  domains?: string;
  totalIntents?: string;
  totalPureDomains?: string;
  call_edges_json?: string;
  cycle_count?: string;
  project_id?: string;
  project_name?: string;
  project_path?: string;
  source_root?: string;
  granularity?: string;
  error?: string;
  warnings?: string;
  projects?: string;
  cycles?: string;
  test_files_excluded?: string;
  graphTooLarge?: string;
  totalNodes?: string;
  totalEdges?: string;
  maxNodes?: string;
  maxEdges?: string;
  tooLargeReason?: string;
  availableProjects?: string;
  autoClusterEligible?: string;
  clusterCount?: string;
  totalRawEntities?: string;
}

export interface GraphData {
  nodes: GraphNode[];
  edges: GraphEdge[];
  metadata?: GraphMetadata & Record<string, string | undefined>;
}

export interface DeploymentZoneMetaDto {
  id: string;
  title: string;
  subtitle: string;
  provider: string;
  icon: string;
  count: number;
}

export interface DeploymentMetadata {
  zones?: DeploymentZoneMetaDto[];
  stats?: Record<string, number>;
}

export interface DeploymentGraphData {
  nodes: GraphNode[];
  edges: GraphEdge[];
  metadata?: DeploymentMetadata;
}

export interface OntologyCategory {
  kind: string;
  label: string;
  icon: string;
  count: number;
  layerId: number;
}

export interface OntologyLayer {
  layerId: number;
  name: string;
  title: string;
  description: string;
  icon: string;
  totalCount: number;
  categories: OntologyCategory[];
}

export interface OntologyLayersResponse {
  layers: OntologyLayer[];
  totalNodes: number;
  totalEdges: number;
}

// ============================================================================
// Request Payloads
// ============================================================================

export interface HandshakeRequest {
  clientVersion: string;
  clientName?: string;
  workspacePath?: string;
}

export interface PingRequest {
  timestamp: number;
}

export interface GetArchitectureRequest {
  projectFilter?: string;
  format?: 'graph' | 'mermaid' | 'c4';
  includeLibraries?: boolean;
  maxNodes?: number;
  maxEdges?: number;
  force?: boolean;
}

export interface GetDependenciesRequest {
  projectName?: string;
  includeIncoming?: boolean;
  includeOutgoing?: boolean;
}

export interface GetSymbolNeighborhoodRequest {
  symbolName: string;
  depth?: number;
}

export interface GetCallChainRequest {
  fromSymbol: string;
  toSymbol?: string;
  maxDepth?: number;
}

export interface GetImpactRequest {
  symbolName: string;
}

export interface ExecuteCypherRequest {
  query: string;
  parameters?: Record<string, unknown>;
}

export type ProgressDetailLevel = 'quiet' | 'summary' | 'standard' | 'verbose';

export interface TriggerScanRequest {
  targetPath?: string;
  clear?: boolean;
  detail?: ProgressDetailLevel;
}

// ============================================================================
// Response & Event Payloads
// ============================================================================

export interface HandshakeResponse {
  serverVersion: string;
  workspaceRoot: string;
  dbPath: string;
  totalNodes: number;
  totalEdges: number;
  capabilities: string[];
  isSchemaOutdated?: boolean;
  schemaVersion?: number;
  currentSchemaVersion?: number;
  isScanning?: boolean;
  isMigrating?: boolean;
  scanProgress?: ScanProgressEvent;
}

export interface PongResponse {
  clientTimestamp: number;
  serverTimestamp: number;
}

export interface QueryResponse {
  success: boolean;
  errorMessage?: string;
  graph?: GraphData;
  rawJson?: string;
}

export interface ErrorResponse {
  code: string;
  message: string;
  details?: string;
}

export interface GraphPatchEvent {
  timestamp: number;
  addedNodes: GraphNode[];
  updatedNodes: GraphNode[];
  removedNodeIds: string[];
  addedEdges: GraphEdge[];
  removedEdgeIds: string[];
}

export interface ScanProgressEvent {
  phase: string;
  stage?: string;
  tag?: string;
  isMigrating?: boolean;
  fromVersion?: number;
  toVersion?: number;
  percentage: number;
  currentFile?: string;
  message?: string;
  currentItem?: string;
  totalFiles?: number;
  processedFiles?: number;
}

// ============================================================================
// Semantic Invariant Gates (SIG) DTOs
// ============================================================================

export interface GateViolationDto {
  gateId: string;
  file?: string;
  line: number;
  column: number;
  symbol?: string;
  target?: string;
  message?: string;
  fingerprint: string;
  isTolerated: boolean;
  nodeId?: string;
  targetNodeId?: string;
}

export interface GateThresholdSettingsDto {
  warning?: number;
  error?: number;
}

export interface GateItemDto {
  id: string;
  name: string;
  category: string;
  platform: string;
  scope: string;
  dimension: string;
  severity: string;
  description?: string;
  remediation?: string;
  message?: string;
  target?: string;
  thresholds?: GateThresholdSettingsDto;
  query: string;
  source: string;
  ratchetEnabled: boolean;
  baselinePath?: string;
  status: 'Passed' | 'PassedTolerated' | 'Warning' | 'FailedNew' | 'Error' | 'Pending' | 'Evaluating' | string;
  totalViolations: number;
  newViolationsCount: number;
  toleratedViolationsCount: number;
  baselineCount: number;
  canRatchetDown: boolean;
  durationMs: number;
  errorMessage?: string;
  violations: GateViolationDto[];
}

export interface GateSuiteSummaryDto {
  totalGates: number;
  passedCount: number;
  failedCount: number;
  warningCount?: number;
  newViolationsCount: number;
  toleratedViolationsCount: number;
  ratchetOpportunities: number;
  isSuccess: boolean;
  totalDurationMs: number;
  gates: GateItemDto[];
}

export interface EvaluateGatesRequestDto {
  gateId?: string;
}

export interface RatchetGatesRequestDto {
  gateId?: string;
  updateAll?: boolean;
}

export interface RatchetGatesResponseDto {
  success: boolean;
  updatedGatesCount: number;
  message: string;
  suite?: GateSuiteSummaryDto;
}

export interface InitGatesRequestDto {
  overwrite?: boolean;
}

export interface SaveGateRequestDto {
  gate: Partial<GateItemDto>;
  targetPath?: string;
}

export interface SaveGateResponseDto {
  success: boolean;
  message: string;
  filePath?: string;
  gate?: GateItemDto;
  suite?: GateSuiteSummaryDto;
}

export interface TestGateRequestDto {
  query: string;
  gateId?: string;
  parameters?: Record<string, string>;
  message?: string;
  target?: string;
}

export interface TestGateResponseDto {
  success: boolean;
  durationMs: number;
  violationsCount: number;
  violations: GateViolationDto[];
  projectedColumns: string[];
  missingColumns: string[];
  error?: string;
}

export type EvidenceKind =
  | 'endpoint'
  | 'entrypoint'
  | 'http_call'
  | 'grpc_call'
  | 'wcf_call'
  | 'publish'
  | 'subscribe'
  | 'query'
  | 'procedure'
  | 'orm'
  | 'table'
  | 'config'
  | 'migration'
  | 'library_call'
  | 'test_call'
  | 'type_reference';

export type EvidenceConfidence = 'recorded' | 'inferred';

export interface ArchitectureEvidenceItemDto {
  id: string;
  /** endpoint | http_call | grpc_call | wcf_call | publish | subscribe | query | orm | table | procedure | config | migration | type_reference */
  kind: EvidenceKind | string;
  /** Badge text: POST, GET, PUBLISH, SUBSCRIBE, SELECT, INSERT, ORM, CONFIG, ... */
  operation: string;
  title: string;
  filePath: string;
  lineStart?: number | null;
  lineEnd?: number | null;
  confidence?: EvidenceConfidence;
  codeSnippet?: string;
  callerSymbol?: string;
  targetSymbol?: string;
  serviceName?: string;
  reason: string;
}

export interface DatabaseEvidenceResponseDto {
  databaseId: string;
  databaseName: string;
  engine: string;
  schema: string;
  serviceId?: string;
  totalCount: number;
  items: ArchitectureEvidenceItemDto[];
  warnings?: string[];
}

export interface EdgeEvidenceResponseDto {
  sourceId: string;
  targetId: string;
  edgeKind: string;
  totalCount: number;
  items: ArchitectureEvidenceItemDto[];
  warnings?: string[];
}

export interface NodeEvidenceResponseDto {
  nodeId: string;
  nodeName: string;
  nodeKind: string;
  totalCount: number;
  items: ArchitectureEvidenceItemDto[];
  warnings?: string[];
}

// ============================================================================
// Ontology Schema & Live Workspace Telemetry DTOs (/api/ontology)
// ============================================================================

export type OntologyEdgeCategoryId = 'control_flow' | 'data_flow' | 'type_dependency' | 'structural' | string;

export interface OntologyLayerMetaDto {
  layerId: number;
  key: string;
  name: string;
  title: string;
  description: string;
}

export interface OntologyEdgeCategoryMetaDto {
  id: OntologyEdgeCategoryId;
  label: string;
  description: string;
}

export interface OntologyPropertySchemaDto {
  name: string;
  sourceName: string;
  type: string;
  description: string;
  inheritedFrom?: string;
}

export interface OntologyOutboundEdgeSchemaDto {
  rel: string;
  toKind: string;
  category: OntologyEdgeCategoryId;
  description: string;
  inheritedFrom?: string;
}

export interface OntologyInboundEdgeSchemaDto {
  rel: string;
  fromKind: string;
  category: OntologyEdgeCategoryId;
  description: string;
  inheritedFrom?: string;
}

export interface OntologyNodeSchemaDto {
  kind: string;
  pluralLabel: string;
  layerId: number;
  layerKey: string;
  icon: string;
  order: number;
  idScheme: string;
  purpose: string;
  isAbstract?: boolean;
  extends?: string;
  ancestors?: string[];
  subtypes?: string[];
  properties: OntologyPropertySchemaDto[];
  outEdges: OntologyOutboundEdgeSchemaDto[];
  inEdges: OntologyInboundEdgeSchemaDto[];
  inheritedOutEdges?: OntologyOutboundEdgeSchemaDto[];
  inheritedInEdges?: OntologyInboundEdgeSchemaDto[];
  sampleCypher: string;
}

export interface OntologyEdgePropertySchemaDto {
  name: string;
  type: string;
  description: string;
}

export interface OntologyEdgePairSchemaDto {
  fromKind: string;
  toKind: string;
}

export interface OntologyRelationshipSchemaDto {
  rel: string;
  category: OntologyEdgeCategoryId;
  description: string;
  properties: OntologyEdgePropertySchemaDto[];
  pairs: OntologyEdgePairSchemaDto[];
}

export interface OntologySchemaDocumentDto {
  schemaVersion: string;
  layers: OntologyLayerMetaDto[];
  edgeCategories: OntologyEdgeCategoryMetaDto[];
  commonProperties: OntologyPropertySchemaDto[];
  nodes: OntologyNodeSchemaDto[];
  relationships: OntologyRelationshipSchemaDto[];
}

export interface OntologyObservedTripleDto {
  fromKind: string;
  rel: string;
  toKind: string;
  count: number;
}

export interface OntologyWorkspaceStatsDto {
  totalNodes: number;
  totalEdges: number;
  nodeCounts: Record<string, number>;
  relationshipCounts: Record<string, number>;
  observedTriples: OntologyObservedTripleDto[];
}

export interface OntologySchemaResponseDto {
  schema: OntologySchemaDocumentDto;
  workspace: OntologyWorkspaceStatsDto;
}

// ============================================================================
// Envelope Message
// ============================================================================

export interface WebSocketMessage<T = unknown> {
  type: MessageType;
  requestId: string;
  payload: T;
}
