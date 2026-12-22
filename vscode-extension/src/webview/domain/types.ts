import type cytoscape from 'cytoscape';
import { GraphData, GraphNode } from '../../../../proto/types';

export type PresentationMode = 'graph' | 'grid' | 'matrix';

export type NodeContentMode = 'icon' | 'code' | 'icon-code' | 'metric';
export type NodeSizingMode = 'uniform' | 'sqrt-weight' | 'degree';
export type NodeLabelMode = 'show' | 'hover' | 'hide';

export type DomainLayoutName =
  | 'concentric'
  | 'concentric-gravity'
  | 'concentric-onion'
  | 'concentric-centrality'
  | 'concentric-backbone'
  | 'concentric-equispaced'
  | 'concentric-barycentric'
  | 'concentric-polar-force'
  | 'concentric-sectors'
  | 'swimlanes'
  | 'clusters'
  | 'hive'
  | 'matrix'
  | 'cose'
  | 'dagre'
  | 'mermaid'
  | 'orbital-3d';

export type EdgeCurveMode = 'bezier' | 'straight' | 'avoid-inner';

export type EntityKind =
  | 'Domain'
  | 'BoundedContext'
  | 'Cluster'
  | 'Group'
  | 'Module'
  | 'Workload'
  | 'App'
  | 'Service'
  | 'Ingress'
  | 'Worker'
  | 'CliTool'
  | 'Library'
  | 'TestSuite'
  | 'Endpoint'
  | 'EntryPoint'
  | 'Job'
  | 'Policy'
  | 'Database'
  | 'DbSchema'
  | 'Table'
  | 'Procedure'
  | 'Query'
  | 'DataSet'
  | 'Cache'
  | 'Transaction'
  | 'Topic'
  | 'Message'
  | 'Cloud'
  | 'CloudResource'
  | 'CloudService'
  | 'ExternalService'
  | 'Type'
  | 'Interface'
  | 'Enum'
  | 'Struct'
  | 'Function'
  | 'Member'
  | 'Scope'
  | 'Parameter'
  | 'CallArgument'
  | 'CallLiteral'
  | 'Project'
  | 'Package'
  | 'Folder'
  | 'File'
  | 'GitSettings'
  | 'Unknown';

export type SmartGroupKey =
  | 'prefix'
  | 'folder'
  | 'language'
  | 'framework'
  | 'domain'
  | 'tier'
  | 'connectivity'
  | 'twins'
  | 'component';

export interface SmartGroupRule {
  scopeKinds?: EntityKind[];
  key?: SmartGroupKey;
  keyValue?: string;
  depth?: number;
  query?: string;
}

export interface CustomNodeGroup {
  id: string;
  name: string;
  nodeIds: string[];
  collapsed: boolean;
  rule?: SmartGroupRule;
  batchId?: string;
  batchLabel?: string;
}

export interface CustomNodeGroupInput {
  name: string;
  nodeIds: string[];
  rule?: SmartGroupRule;
  batchId?: string;
  batchLabel?: string;
}

export interface DomainProjectInfo {
  id: string;
  name: string;
  kind?: string;
  role?: string;
  primaryRole?: string;
  secondaryRoles?: string[];
  filePath?: string;
  lineStart?: number;
  isLibrary?: boolean;
  gitBranch?: string;
}

export interface SelectedNodeDetail {
  id: string;
  name: string;
  displayName: string;
  kind: EntityKind;
  primaryRole?: string;
  secondaryRoles?: string[];
  properties?: Record<string, string>;
  domain?: string;
  displayTag: string;
  bgColor: string;
  borderColor: string;
  framework?: string;
  language?: string;
  gitBranch?: string;
  primaryFilePath?: string;
  primaryLineStart?: number;
  projects: DomainProjectInfo[];
  inboundCallsCount: number;
  outboundCallsCount: number;
  dbCount: number;
  messagingCount: number;
  fileCount?: number;
  tier?: number;
  tierLabel?: string;
  tierReason?: string;
  isGroup?: boolean;
  groupType?: 'category' | 'custom' | 'cluster';
  groupKind?: EntityKind;
  customGroupId?: string;
  memberIds?: string[];
  memberNodes?: SelectedNodeDetail[];
  internalConnections?: ConnectionDetailItem[];
}

export interface ConnectionDetailItem {
  id: string;
  sourceId: string;
  sourceName: string;
  targetId: string;
  targetName: string;
  category: 'service_call' | 'database' | 'messaging' | 'external' | 'library' | 'test' | 'deployment';
  kind: string;
  label: string;
  count: number;
  isTransitive: boolean;
  isInferred?: boolean;
  viaNames?: string[];
}

export interface SelectedEdgeDetail {
  id: string;
  sourceId: string;
  sourceName: string;
  sourceKind: EntityKind;
  sourceTag: string;
  sourceBgColor: string;
  targetId: string;
  targetName: string;
  targetKind: EntityKind;
  targetTag: string;
  targetBgColor: string;
  isBidirectional: boolean;
  hasForward: boolean;
  hasReverse: boolean;
  totalInteractions: number;
  directCallsCount: number;
  messagingCount: number;
  transitiveCount: number;
  inferredCount?: number;
  dbCount: number;
  primaryCategory: 'service_call' | 'database' | 'messaging' | 'external' | 'library' | 'deployment' | 'mixed';
  items: ConnectionDetailItem[];
}

export type DomainNodeDetail = SelectedNodeDetail;

export interface OrbitLegendItem {
  levelIndex: number;
  shortLabel: string;
  title: string;
  count: number;
  radius: number;
  nodeIds: string[];
}

export interface DomainArchitectureViewProps {
  graph: GraphData | null;
  onFocusInFlow?: (projectName: string) => void;
  onOpenFile?: (filePath: string, lineStart?: number) => void;
  onSelectNode?: (node: GraphNode | null) => void;
  onSwitchToContexts?: () => void;
  onSetDomainOverride?: (serviceName: string, domain: string, context?: string, reset?: boolean) => void;
  availableDomains?: string[];
}

export interface DomainGroupSummary {
  domainKey: string;
  displayName: string;
  nodes: SelectedNodeDetail[];
  databases: SelectedNodeDetail[];
  topics: SelectedNodeDetail[];
  externalServices: SelectedNodeDetail[];
}

export interface GraphCyNodeData extends cytoscape.NodeDataDefinition {
  id: string;
  name?: string;
  displayLabel?: string;
  displayName?: string;
  rawLabel?: string;
  kind: EntityKind | string;
  shape?: cytoscape.Css.NodeShape | string;
  size?: number;
  bgColor?: string;
  borderColor?: string;
  badgeSvg?: string;
  echelonTier?: number;
  isGroup?: string;
  groupType?: string;
  isCluster?: string;
  parentClusterId?: string;
  inboundCalls?: number;
  outboundCalls?: number;
  dbCount?: number;
  messagingCount?: number;
}

export interface GraphCyEdgeData extends cytoscape.EdgeDataDefinition {
  id: string;
  source: string;
  target: string;
  category: 'service_call' | 'database' | 'messaging' | 'external' | 'library' | 'test' | 'deployment' | 'mixed';
  label: string;
  kind?: string;
  count?: number;
  isTransitive?: string;
  isInferred?: string;
  wiringOnly?: string;
  hasCallWeight?: string;
  weight?: number;
  arrowScale?: number;
  isBidirectional?: string;
  ctrlDist?: string;
  ctrlWeight?: string;
}

export interface GraphCyNodeDefinition extends cytoscape.NodeDefinition {
  data: GraphCyNodeData;
}

export interface GraphCyEdgeDefinition extends cytoscape.EdgeDefinition {
  data: GraphCyEdgeData;
}
