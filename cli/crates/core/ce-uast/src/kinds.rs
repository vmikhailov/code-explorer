//! Compact `u8` UAST syntax kind enums and `u32` modifier bitflags matching C# `SyntaxNodes.cs`.

use serde::{Deserialize, Serialize};

/// Bitflags for declaration modifiers (exact bit layout of C# `SyntaxModifiers`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[repr(transparent)]
pub struct SyntaxModifiers(pub u32);

impl SyntaxModifiers {
    pub const NONE: Self = Self(0);
    pub const PUBLIC: Self = Self(1 << 0);
    pub const PRIVATE: Self = Self(1 << 1);
    pub const PROTECTED: Self = Self(1 << 2);
    pub const INTERNAL: Self = Self(1 << 3);
    pub const STATIC: Self = Self(1 << 4);
    pub const ABSTRACT: Self = Self(1 << 5);
    pub const VIRTUAL: Self = Self(1 << 6);
    pub const OVERRIDE: Self = Self(1 << 7);
    pub const SEALED: Self = Self(1 << 8);
    pub const READONLY: Self = Self(1 << 9);
    pub const CONST: Self = Self(1 << 10);
    pub const ASYNC: Self = Self(1 << 11);
    pub const UNSAFE: Self = Self(1 << 12);
    pub const EXTERN: Self = Self(1 << 13);
    pub const PARTIAL: Self = Self(1 << 14);
    pub const MUTABLE: Self = Self(1 << 15);
    pub const EXPORT: Self = Self(1 << 16);
    pub const DEFAULT: Self = Self(1 << 17);
    pub const DATA: Self = Self(1 << 18);
    /// Recursive binding/function (`let rec` in F#/OCaml, recursive clauses in Elixir/Haskell).
    pub const RECURSIVE: Self = Self(1 << 19);

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub const fn visibility_str(self, default_vis: &'static str) -> &'static str {
        if self.contains(Self::PUBLIC) {
            "public"
        } else if self.contains(Self::PROTECTED) && self.contains(Self::INTERNAL) {
            "protected internal"
        } else if self.contains(Self::PRIVATE) && self.contains(Self::PROTECTED) {
            "private protected"
        } else if self.contains(Self::PROTECTED) {
            "protected"
        } else if self.contains(Self::INTERNAL) {
            "internal"
        } else if self.contains(Self::PRIVATE) {
            "private"
        } else {
            default_vis
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum SyntaxKind {
    Document,
    NamespaceDeclaration,
    ImportDeclaration,
    TypeDeclaration,
    ImplDeclaration,
    FunctionDeclaration,
    ParameterDeclaration,
    MemberDeclaration,
    VariableDeclaration,
    Annotation,
    BaseTypeClause,
    TypeReference,
    BlockStatement,
    ControlFlowStatement,
    CatchClause,
    ReturnStatement,
    SqlStatement,
    LiteralExpression,
    InterpolatedStringExpression,
    IdentifierExpression,
    MemberAccessExpression,
    IndexExpression,
    Argument,
    CallExpression,
    BinaryExpression,
    UnaryExpression,
    AssignmentExpression,
    ConditionalExpression,
    CollectionExpression,
    LambdaExpression,
    KeyValueExpression,
    TypeCastExpression,
    UiElement,
    Pattern,
    ParenthesizedExpression,
    SyntaxList,
    EffectBlock,
    WorkspaceDeclaration,
    ProjectDeclaration,
    PropertySheetDeclaration,
    PackageDependency,
    ProjectReference,
    BuildProperty,
    FileEntry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum TypeSyntaxKind {
    Class,
    Interface,
    Struct,
    Enum,
    Record,
    Trait,
    Protocol,
    ObjectSingleton,
    CompanionObject,
    TypeAlias,
    Union,
    GraphQlType,
    /// Algebraic sum type / Discriminated Union (F#, Rust, Swift, Scala, Haskell, OCaml).
    SumType,
}

impl TypeSyntaxKind {
    #[inline]
    pub const fn as_type_kind_str(self) -> &'static str {
        if let Some(s) = self.as_oop_type_kind_str() {
            s
        } else {
            self.as_adt_type_kind_str()
        }
    }

    #[inline]
    const fn as_oop_type_kind_str(self) -> Option<&'static str> {
        match self {
            Self::Class => Some("class"),
            Self::Interface => Some("interface"),
            Self::Struct => Some("struct"),
            Self::Enum => Some("enum"),
            Self::Record => Some("record"),
            Self::Trait => Some("trait"),
            Self::Protocol => Some("protocol"),
            _ => None,
        }
    }

    #[inline]
    const fn as_adt_type_kind_str(self) -> &'static str {
        match self {
            Self::ObjectSingleton => "object",
            Self::CompanionObject => "companion_object",
            Self::TypeAlias => "type_alias",
            Self::Union => "union",
            Self::GraphQlType => "graphql_type",
            _ => "sum_type",
        }
    }

    pub fn from_type_kind_str(raw: Option<&str>) -> Self {
        let Some(s) = raw else {
            return Self::Class;
        };
        for &(label, kind) in OOP_TYPE_KIND_LABELS.iter().chain(ADT_TYPE_KIND_LABELS) {
            if s == label {
                return kind;
            }
        }
        Self::Class
    }
}

const OOP_TYPE_KIND_LABELS: &[(&str, TypeSyntaxKind)] = &[
    ("interface", TypeSyntaxKind::Interface),
    ("struct", TypeSyntaxKind::Struct),
    ("enum", TypeSyntaxKind::Enum),
    ("record", TypeSyntaxKind::Record),
    ("trait", TypeSyntaxKind::Trait),
    ("protocol", TypeSyntaxKind::Protocol),
];

const ADT_TYPE_KIND_LABELS: &[(&str, TypeSyntaxKind)] = &[
    ("object", TypeSyntaxKind::ObjectSingleton),
    ("companion_object", TypeSyntaxKind::CompanionObject),
    ("union", TypeSyntaxKind::Union),
    ("sum_type", TypeSyntaxKind::SumType),
    ("type_alias", TypeSyntaxKind::TypeAlias),
    ("typedef", TypeSyntaxKind::TypeAlias),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum FunctionSyntaxKind {
    Function,
    Method,
    Constructor,
    Destructor,
    Accessor,
    Operator,
    Macro,
}

impl FunctionSyntaxKind {
    #[inline]
    pub const fn as_member_kind_str(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Method => "method",
            Self::Constructor => "constructor",
            Self::Destructor => "destructor",
            Self::Accessor => "accessor",
            Self::Operator => "operator",
            Self::Macro => "macro",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum MemberSyntaxKind {
    Field,
    Property,
    Event,
    Constant,
    EnumMember,
    /// Algebraic sum-type / Discriminated Union case variant with optional payload types.
    Variant,
}

impl MemberSyntaxKind {
    #[inline]
    pub const fn as_member_kind_str(self) -> &'static str {
        match self {
            Self::Field => "field",
            Self::Property => "property",
            Self::Event => "event",
            Self::Constant => "constant",
            Self::EnumMember => "enum_member",
            Self::Variant => "variant",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ParameterPassingMode {
    Value,
    Ref,
    Out,
    In,
    RefBorrow,
    MutBorrow,
    VariadicArgs,
    VariadicKwargs,
    Receiver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum TypeRefKind {
    Named,
    Generic,
    Array,
    Slice,
    Tuple,
    Pointer,
    Reference,
    Nullable,
    Union,
    Intersection,
    Function,
    Channel,
    Annotation,
    Predefined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum IdentifierRole {
    Symbol,
    Type,
    Member,
    SelfRef,
    SuperRef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum PatternKind {
    Binding,
    Object,
    Array,
    Tuple,
    Rest,
    As,
    Pair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum SyntaxListKind {
    General,
    Expressions,
    Arguments,
    Parameters,
    TypeArguments,
    TypeParameters,
    Attributes,
    Declarations,
    Imports,
    Exports,
    SwitchArms,
    Initializer,
    Clauses,
    TopLevelStatement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum LiteralSyntaxKind {
    String,
    RawString,
    Char,
    Integer,
    Float,
    Boolean,
    Null,
    Regex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum CallSyntaxKind {
    Function,
    Method,
    Constructor,
    Macro,
    SuperConstructor,
    ThisConstructor,
    /// Pipeline stage invocation (`|>` in F#/Elixir/OCaml/Gleam, `->`/`->>` in Clojure).
    Pipe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum CallValueSemantics {
    None = 0,
    IdentityConversion,
    StringFormat,
    EnvironmentOrConfigLookup,
    ByteOrBase64Decode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ControlFlowKind {
    Expression,
    If,
    Loop,
    Switch,
    Try,
    Using,
    Lock,
    Defer,
    Goroutine,
    Branch,
    Throw,
    NoOp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum SqlOperationKind {
    Select,
    Insert,
    Update,
    Delete,
    CreateTable,
    AlterTable,
    DropTable,
    CreateProcedure,
    CreateFunction,
    CreateView,
    CreateTrigger,
    CreateDatabase,
    Exec,
    Merge,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum CollectionSyntaxKind {
    Array,
    Object,
    Map,
    Set,
    Tuple,
}

/// Canonical Layer 3 control-flow `Scope` taxonomy (replaces string-based `canonical_scope_kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ScopeKind {
    Branch,
    Loop,
    Try,
    Catch,
    Finally,
    Resource,
    Lock,
    TaskSpawn,
    /// Monadic / computation-expression effect block (F# `async {}`/`task {}`, Haskell `do`, Scala `for ... yield`, Elixir `with`).
    Effect,
}

impl ScopeKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Branch => "branch",
            Self::Loop => "loop",
            Self::Try => "try",
            Self::Catch => "catch",
            Self::Finally => "finally",
            Self::Resource => "resource",
            Self::Lock => "lock",
            Self::TaskSpawn => "task_spawn",
            Self::Effect => "effect",
        }
    }
}

/// Hint for classifying a `ProjectDeclaration`'s architectural role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ProjectRoleHint {
    #[default]
    Unknown,
    Service,
    Library,
    Application,
    Cli,
    Frontend,
    TestSuite,
    Infrastructure,
    Tool,
}

/// Kind of cross-manifest property sheet (`Directory.Build.props`, `Directory.Packages.props`, `tsconfig.json`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum PropertySheetKind {
    #[default]
    General,
    BuildProps,
    PackageVersions,
    CompilerConfig,
    WorkspaceConfig,
}

/// Dependency scope declared in a project manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum DependencyScope {
    #[default]
    Runtime,
    Dev,
    Build,
    Optional,
    Peer,
    Test,
}

/// Kind of local project / workspace reference in a manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ProjectRefKind {
    #[default]
    ProjectRef,
    SolutionMember,
    WorkspaceGlob,
    IncludeGlob,
    ExcludeGlob,
}

/// Kind of explicit file entry declared in a project manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum FileEntryKind {
    #[default]
    Source,
    Config,
    Content,
    Resource,
    Excluded,
}
