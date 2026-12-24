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
mod languages;
mod lifecycles;
mod managed_tags;
mod media;
mod relations;
mod segments;
mod selections;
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
    CardExport, CardFilter, CardProperty, CardPropertyChanges, CardStatus, CardSummary, ExportFile,
    ExportFormat, ExportStatus, Facet, FacetValue, NewCardDefinition, NewCardExport, SortDirection,
};
pub use client::{API_URL, Client, Download, http_client};
pub use destinations::{
    Destination, DestinationChanges, DestinationEndpoint, DestinationEntries, DestinationEntry,
    DestinationEntrySearch, DestinationFilter, DestinationVersion, EndpointChanges,
    EndpointContent, EndpointProperty, FirstVersion, NewDestination, NewEndpoint, Publication,
    PublicationStep, VersionAccess, VersionChanges, VersionLanguage, VersionState,
};
pub use error::Error;
pub use events::{
    Acknowledged, CreatedEventDestination, Event, EventBatch, EventDelivery, EventDeliveryStatus,
    EventDestination, EventDestinationChanges, EventDestinationSettings, EventDestinationStatus,
    EventDestinationType, EventPage, EventPosition, EventStream, EventType, EventsMetadata,
    NewEventDestination,
};
pub use languages::{Language, Languages};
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
    ColorProfile, Conversion, ConversionJobStatus, ConversionMetadata, ConversionMode,
    ConversionParameters, ConversionPreset, ConversionPresetSettings, ConvertedImage,
    ImageConversion, ImageConversionJob, ImageFormat, NewConversionPreset,
};
pub use relations::{
    NewRelationDefinition, RelationChanges, RelationDefinition, RelationFilter, RelationMatch,
    RelationStatus,
};
pub use reqwest::Body;
pub use segments::{
    NewSegment, Segment, SegmentChanges, SegmentFilter, SegmentStatus, SegmentType,
};
pub use selections::{
    NewSelection, Selection, SelectionContent, SelectionDirection, SelectionFilter, SelectionOrder,
    SelectionOrderDirection, SelectionRelated, SelectionSegments, SelectionSettings,
};
pub use sources::{
    EntryValue, IngestReceipt, NamedProperty, NewFolder, NewSource, PropertyDefinition,
    PropertyType, Source, SourceChanges, SourceEntry, SourceFilter, SourceFolder, SourceProperty,
    SourceStatus, SourceType, StoredEntry, StoredValue,
};
