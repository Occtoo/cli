//! Rust client for the Occtoo API.
//!
//! The crate talks to Occtoo over HTTP and nothing else: it never reads the environment, the
//! terminal or the OS keychain. The caller decides where credentials come from and where a
//! [`Session`] is kept.

#![warn(missing_docs)]

mod applications;
mod assets;
mod auth;
mod cards;
mod client;
mod destinations;
mod error;
mod events;
mod lifecycles;
mod managed_tags;
mod media;
mod relations;
mod segments;
mod sources;

pub use applications::{
    AccessOption, Application, ApplicationFilter, ApplicationSettings, CreatedApplication,
    GrantType, NewApplication,
};
pub use assets::{
    AssetLinks, AssetState, AssetStatus, CompletedAssets, NewAsset, StoredFile, UploadLink,
};
pub use auth::{AUTH_URL, Authority, Credential, DeviceCode, Session};
pub use cards::{
    CardDefinition, CardDefinitionChanges, CardEntries, CardEntry, CardEntrySearch, CardEntrySort,
    CardFilter, CardProperty, CardPropertyChanges, CardStatus, CardSummary, Facet, FacetValue,
    NewCardDefinition, SortDirection,
};
pub use client::{API_URL, Client, http_client};
pub use destinations::{
    Destination, DestinationChanges, DestinationEndpoint, DestinationEntries, DestinationEntry,
    DestinationEntrySearch, DestinationFilter, DestinationVersion, EndpointChanges,
    EndpointContent, EndpointProperty, FirstVersion, NewDestination, NewEndpoint, Publication,
    PublicationStep, VersionAccess, VersionChanges, VersionLanguage, VersionState,
};
pub use error::Error;
pub use events::{
    Acknowledged, Event, EventBatch, EventPage, EventPosition, EventStream, EventType,
    EventsMetadata,
};
pub use lifecycles::{
    EntryAssessment, EntryReadiness, Lifecycle, LifecycleFilter, LifecycleInitialization,
    LifecyclePreview, LifecycleRevision, LifecycleState, Readiness, ReadinessState, RuleAssessment,
    SampleDistribution, SavedAssessment, StepAssessment, StepReadiness,
};
pub use managed_tags::{
    ManagedTag, ManagedTagFilter, ManagedTagSettings, ManagedTagType, ManagedTagValue,
    ManagedTagValueFilter, ManagedTagValueSettings, NewManagedTag, NewManagedTagValue, TagText,
};
pub use media::{
    Conversion, ConversionMode, ConversionParameters, ConversionPreset, ConversionPresetSettings,
    ConvertedImage, ImageConversion, ImageFormat, NewConversionPreset,
};
pub use relations::{
    NewRelationDefinition, RelationChanges, RelationDefinition, RelationFilter, RelationMatch,
    RelationStatus,
};
pub use segments::{
    NewSegment, Segment, SegmentChanges, SegmentFilter, SegmentStatus, SegmentType,
};
pub use sources::{
    EntryValue, IngestReceipt, NamedProperty, NewFolder, NewSource, PropertyDefinition,
    PropertyType, Source, SourceChanges, SourceEntry, SourceFilter, SourceFolder, SourceProperty,
    SourceStatus, SourceType, StoredEntry, StoredValue,
};
