use crate::{
    FormatError, FORMAT_VERSION, MAX_APP_ID_BYTES, MAX_BINARY_BYTES, MAX_CAPABILITIES,
    MAX_CATALOG_BYTES, MAX_CATALOG_ENTRIES, MAX_DISPLAY_NAME_BYTES, MAX_GLYPH_BYTES,
    MAX_MANIFEST_BYTES, MAX_PACKAGE_BYTES, MAX_PACKAGE_URL_BYTES, MAX_SHORT_LABEL_BYTES,
    MAX_SUMMARY_BYTES, MAX_VERSION_BYTES,
};
use kobo_json::Value;
use kobo_policy::{Capability, Declared};
use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

const MANIFEST_FIELDS: [&str; 11] = [
    "format_version",
    "id",
    "display_name",
    "short_label",
    "summary",
    "version",
    "minimum_cobalt_version",
    "glyph",
    "capabilities",
    "binary_sha256",
    "binary_bytes",
];
const CATALOG_FIELDS: [&str; 2] = ["format_version", "entries"];
const ENTRY_FIELDS: [&str; 4] = ["manifest", "package_url", "package_sha256", "package_bytes"];
const MAX_CAPABILITY_NAME_BYTES: usize = 32;

/// The applications Cobalt ships, then the names the runtime keeps for itself
/// under its state folder.
///
/// An application's saved state lives in a folder named after its identifier,
/// beside the runtime's own records: the browsers the owner linked, the update
/// switches, the untested-reader acceptances, the notice inbox, the touch
/// calibration, the time zone the owner picked, the reason the last update
/// failed, and a check for updates asked for from a computer with its answer. An application published under one of those names would be handed
/// that record as its own state, to read and to rewrite. A name the runtime
/// starts keeping there has to be added here in the same change, and a test
/// in the runtime reads its own sources to hold it to that.
static PUBLIC_RESERVED_APP_IDS: &[&str] = &[
    "books",
    "cobalt",
    "kobod",
    "launcher",
    "settings",
    "store",
    "terminal",
    "accepted-untested",
    "app-link",
    "auto-update",
    "last-update-error",
    "notices",
    "printer",
    "time-zone",
    "touch-calibration",
    "update-answer",
    "update-ask",
];

/// Platform-owned application identifiers that public packages may not use.
#[must_use]
pub fn public_reserved_app_ids() -> &'static [&'static str] {
    PUBLIC_RESERVED_APP_IDS
}

/// Returns whether `id` is reserved for Cobalt itself.
#[must_use]
pub fn is_public_reserved_app_id(id: &str) -> bool {
    PUBLIC_RESERVED_APP_IDS.contains(&id)
}

/// The first runtime that reads [`crate::CATALOG_FILE`], the catalog that
/// names the application marks.
pub const FIRST_MARKED_RUNTIME: &str = "0.3.34";

/// Returns whether runtimes up to and including 0.3.33 can draw this glyph.
///
/// Those runtimes refuse a whole catalog when one entry names a glyph outside
/// this list, so the list is frozen: it is what they shipped with, and it is
/// what [`Catalog::for_earlier_runtimes`] keeps [`crate::EARLIER_CATALOG_FILE`]
/// to.
#[must_use]
pub fn is_earlier_glyph(name: &str) -> bool {
    matches!(
        name,
        "app"
            | "book"
            | "note"
            | "clock"
            | "settings"
            | "folder"
            | "chart"
            | "search"
            | "wifi"
            | "battery"
            | "reader"
            | "power"
            | "grid"
            | "circle"
            | "check"
            | "terminal"
            | "chat"
            | "news"
            | "rss"
            | "light"
            | "close"
            | "download"
            | "bookmark"
            | "filter"
            | "person"
            | "tag"
            | "globe"
            | "refresh"
            | "more"
            | "bluetooth"
            | "key"
            | "magnet"
            | "play"
            | "pause"
            | "rewind30"
            | "forward30"
            | "volume-down"
            | "volume-up"
            | "more-vertical"
            | "trash"
            | "previous"
            | "next"
            | "plus"
            | "headphones"
    )
}

/// Each glyph name a later runtime draws, beside the earlier glyph that stands
/// in for it in the catalog runtimes up to 0.3.33 read.
///
/// The stand-in is the glyph the application wore before it had a mark of its
/// own, and for the marks that arrived with protocol 18 it is the same glyph a
/// frame below 18 carries in place of the mark. `heart` and
/// `chess-white-knight` were drawable before then but never publishable, so
/// they stand in for themselves nowhere and take the glyph of the application
/// that first wore them.
const MARKS: [(&str, &str); 37] = [
    ("crossword-grid", "grid"),
    ("cell-grid", "grid"),
    ("noughts-crosses", "grid"),
    ("clued-grid", "grid"),
    ("puzzle", "grid"),
    ("remote", "grid"),
    ("chess-white-knight", "grid"),
    ("dice", "circle"),
    ("board-pieces", "circle"),
    ("question", "chat"),
    ("mail", "chat"),
    ("swords", "book"),
    ("map", "book"),
    ("books", "book"),
    ("book-download", "book"),
    ("stack", "book"),
    ("heart", "book"),
    ("flask", "note"),
    ("letter-check", "note"),
    ("music", "note"),
    ("lock", "note"),
    ("quote", "note"),
    ("paperclip", "bookmark"),
    ("cards", "bookmark"),
    ("yarn", "bookmark"),
    ("feather", "app"),
    ("photo", "app"),
    ("binoculars", "search"),
    ("calendar-check", "check"),
    ("checklist", "check"),
    ("house", "light"),
    ("cutlery", "reader"),
    ("comic-panels", "reader"),
    ("inbox", "rss"),
    ("keyboard", "terminal"),
    ("sunrise", "clock"),
    ("screens", "reader"),
];

/// The glyph runtimes up to 0.3.33 are shown in place of `name`: `name`
/// itself when they can draw it, the stand-in from the list of marks when it
/// is one, and nothing for a name no runtime can draw.
#[must_use]
pub fn earlier_glyph(name: &str) -> Option<&str> {
    if is_earlier_glyph(name) {
        return Some(name);
    }
    MARKS
        .iter()
        .find(|(mark, _)| *mark == name)
        .map(|(_, earlier)| *earlier)
}

/// The glyph names that arrived after 0.3.33 and may be published, each of
/// which [`earlier_glyph`] gives a stand-in for.
pub fn mark_names() -> impl Iterator<Item = &'static str> {
    MARKS.iter().map(|(mark, _)| *mark)
}

/// Returns whether a manifest may be published naming this glyph.
///
/// A name is publishable when some runtime can draw it and runtimes up to
/// 0.3.33 have a glyph to be shown instead, which is [`earlier_glyph`]. A
/// newer runtime reads any well-formed name; see [`Manifest::parse_installable`].
#[must_use]
pub fn is_public_glyph(name: &str) -> bool {
    earlier_glyph(name).is_some()
}

/// Returns whether `current` satisfies a manifest's minimum Cobalt version.
#[must_use]
pub fn cobalt_version_at_least(current: &str, minimum: &str) -> bool {
    match (parse_cobalt_version(current), parse_cobalt_version(minimum)) {
        (Some(current), Some(minimum)) => current >= minimum,
        _ => false,
    }
}

/// A validated lowercase SHA-256 digest.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Sha256Digest(String);

impl Sha256Digest {
    /// Parses exactly 64 lowercase hexadecimal characters.
    ///
    /// # Errors
    ///
    /// Returns [`FormatError::InvalidValue`] for any other spelling.
    pub fn parse(value: &str, field: &'static str) -> Result<Self, FormatError> {
        if is_lower_hex(value, 64) {
            Ok(Self(value.to_owned()))
        } else {
            Err(FormatError::InvalidValue {
                field,
                reason: "must be 64 lowercase hexadecimal characters",
            })
        }
    }

    /// The canonical lowercase hexadecimal spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for Sha256Digest {
    type Err = FormatError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value, "sha256")
    }
}

/// Unvalidated owned fields used to construct a [`Manifest`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManifestInput {
    pub id: String,
    pub display_name: String,
    pub short_label: String,
    pub summary: String,
    pub version: String,
    pub minimum_cobalt_version: String,
    pub glyph: String,
    pub capabilities: Vec<String>,
    pub binary_sha256: String,
    pub binary_bytes: u64,
}

/// A fully validated application manifest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Manifest {
    id: String,
    display_name: String,
    short_label: String,
    summary: String,
    version: String,
    minimum_cobalt_version: String,
    glyph: String,
    capabilities: Declared,
    binary_sha256: Sha256Digest,
    binary_bytes: u64,
}

impl Manifest {
    /// Validates fields, rejecting identifiers present in `reserved_ids`.
    ///
    /// # Errors
    ///
    /// Returns an error when any field is malformed, unbounded, reserved, or
    /// contains an invalid capability declaration.
    pub fn new(input: ManifestInput, reserved_ids: &[&str]) -> Result<Self, FormatError> {
        validate_identifier(&input.id, "id", MAX_APP_ID_BYTES)?;
        if reserved_ids.contains(&input.id.as_str()) {
            return Err(FormatError::ReservedAppId(input.id));
        }
        validate_text(&input.display_name, "display_name", MAX_DISPLAY_NAME_BYTES)?;
        validate_text(&input.short_label, "short_label", MAX_SHORT_LABEL_BYTES)?;
        validate_text(&input.summary, "summary", MAX_SUMMARY_BYTES)?;
        validate_version(&input.version, "version")?;
        validate_cobalt_version(&input.minimum_cobalt_version)?;
        validate_identifier(&input.glyph, "glyph", MAX_GLYPH_BYTES)?;
        let capabilities = validate_capabilities(&input.capabilities)?;
        let binary_sha256 = Sha256Digest::parse(&input.binary_sha256, "binary_sha256")?;
        validate_count(input.binary_bytes, "binary_bytes", MAX_BINARY_BYTES)?;

        Ok(Self {
            id: input.id,
            display_name: input.display_name,
            short_label: input.short_label,
            summary: input.summary,
            version: input.version,
            minimum_cobalt_version: input.minimum_cobalt_version,
            glyph: input.glyph,
            capabilities,
            binary_sha256,
            binary_bytes: input.binary_bytes,
        })
    }

    /// Validates fields against Cobalt's public reserved identifiers.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::new`].
    pub fn new_public(input: ManifestInput) -> Result<Self, FormatError> {
        Self::validate_public_manifest(Self::new(input, public_reserved_app_ids())?)
    }

    /// Parses strict UTF-8 manifest JSON with caller-supplied reserved IDs.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid UTF-8/JSON, unknown or duplicate fields,
    /// unsupported format versions, or invalid manifest values.
    pub fn parse(json: &[u8], reserved_ids: &[&str]) -> Result<Self, FormatError> {
        let value = parse_document(json, MAX_MANIFEST_BYTES)?;
        parse_manifest_value(&value, reserved_ids)
    }

    /// Parses strict UTF-8 manifest JSON using Cobalt's reserved IDs.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::parse`].
    pub fn parse_public(json: &[u8]) -> Result<Self, FormatError> {
        Self::validate_public_manifest(Self::parse(json, public_reserved_app_ids())?)
    }

    /// Parses a signed manifest as a reader does before installing or listing
    /// it.
    ///
    /// Everything [`Self::parse_public`] checks except that the glyph is one
    /// every released runtime knows. The glyph only chooses a picture, and a
    /// reader that cannot draw the one named draws the generic application
    /// mark instead, so a later release can give an application a new mark
    /// without this reader refusing it.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::parse`], and refuses a manifest that
    /// asks for shell access.
    pub fn parse_installable(json: &[u8]) -> Result<Self, FormatError> {
        let manifest = Self::parse(json, public_reserved_app_ids())?;
        manifest.ensure_installable()?;
        Ok(manifest)
    }

    fn validate_public_manifest(manifest: Manifest) -> Result<Manifest, FormatError> {
        manifest.ensure_public()?;
        Ok(manifest)
    }

    pub(crate) fn ensure_public(&self) -> Result<(), FormatError> {
        if !is_public_glyph(&self.glyph) {
            return Err(FormatError::InvalidValue {
                field: "glyph",
                reason: "is not a glyph Cobalt runtimes can draw",
            });
        }
        self.ensure_installable()
    }

    pub(crate) fn ensure_installable(&self) -> Result<(), FormatError> {
        if self.capabilities.holds(Capability::Shell) {
            return Err(FormatError::InvalidValue {
                field: "capabilities",
                reason: "public applications cannot request shell access",
            });
        }
        Ok(())
    }

    /// This manifest as runtimes up to 0.3.33 are shown it: identical but for
    /// the glyph, which is [`earlier_glyph`] of this one.
    ///
    /// # Errors
    ///
    /// Refuses a glyph no runtime can draw.
    pub fn for_earlier_runtimes(&self) -> Result<Self, FormatError> {
        let glyph = earlier_glyph(&self.glyph).ok_or(FormatError::InvalidValue {
            field: "glyph",
            reason: "is not a glyph Cobalt runtimes can draw",
        })?;
        Ok(Self {
            glyph: glyph.to_owned(),
            ..self.clone()
        })
    }

    /// Whether `catalog` offers this manifest, which is a bundle's: the same
    /// manifest, or the same manifest as runtimes up to 0.3.33 are shown it.
    ///
    /// The second is the one difference allowed between a bundle and the
    /// entry that sends a reader to it. It is what a reader that falls back to
    /// [`crate::EARLIER_CATALOG_FILE`] finds there, and it is deterministic,
    /// so it admits no manifest the publisher did not sign.
    #[must_use]
    pub fn is_offered_as(&self, offered: &Self) -> bool {
        self == offered
            || self
                .for_earlier_runtimes()
                .is_ok_and(|earlier| earlier == *offered)
    }

    /// Deterministic compact JSON used for signatures.
    #[must_use]
    pub fn to_canonical_json(&self) -> String {
        let mut out = String::with_capacity(512);
        write_manifest(self, &mut out);
        out
    }

    /// Deterministic UTF-8 JSON bytes used for signatures.
    #[must_use]
    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        self.to_canonical_json().into_bytes()
    }

    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[must_use]
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    #[must_use]
    pub fn short_label(&self) -> &str {
        &self.short_label
    }

    #[must_use]
    pub fn summary(&self) -> &str {
        &self.summary
    }

    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    #[must_use]
    pub fn minimum_cobalt_version(&self) -> &str {
        &self.minimum_cobalt_version
    }

    #[must_use]
    pub fn glyph(&self) -> &str {
        &self.glyph
    }

    pub fn capabilities(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.capabilities
            .iter()
            .map(kobo_policy::Capability::manifest_name)
    }

    #[must_use]
    pub fn declared_capabilities(&self) -> &Declared {
        &self.capabilities
    }

    #[must_use]
    pub fn binary_sha256(&self) -> &Sha256Digest {
        &self.binary_sha256
    }

    #[must_use]
    pub fn binary_bytes(&self) -> u64 {
        self.binary_bytes
    }
}

/// Unvalidated package fields used to construct a [`CatalogEntry`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogEntryInput {
    pub manifest: Manifest,
    pub package_url: String,
    pub package_sha256: String,
    pub package_bytes: u64,
}

/// A validated catalog entry and the package carrying its bundle.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogEntry {
    manifest: Manifest,
    package_url: String,
    package_sha256: Sha256Digest,
    package_bytes: u64,
}

impl CatalogEntry {
    /// Validates package metadata around an already validated manifest.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-HTTPS URL, malformed digest, or invalid
    /// package byte count.
    pub fn new(input: CatalogEntryInput) -> Result<Self, FormatError> {
        validate_package_url(&input.package_url)?;
        let package_sha256 = Sha256Digest::parse(&input.package_sha256, "package_sha256")?;
        validate_count(input.package_bytes, "package_bytes", MAX_PACKAGE_BYTES)?;
        Ok(Self {
            manifest: input.manifest,
            package_url: input.package_url,
            package_sha256,
            package_bytes: input.package_bytes,
        })
    }

    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    #[must_use]
    pub fn package_url(&self) -> &str {
        &self.package_url
    }

    #[must_use]
    pub fn package_sha256(&self) -> &Sha256Digest {
        &self.package_sha256
    }

    #[must_use]
    pub fn package_bytes(&self) -> u64 {
        self.package_bytes
    }
}

/// A bounded catalog with unique application identifiers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Catalog {
    entries: Vec<CatalogEntry>,
}

impl Catalog {
    /// Builds a catalog, rejecting too many entries and duplicate app IDs.
    ///
    /// # Errors
    ///
    /// Returns an error when the entry count exceeds [`MAX_CATALOG_ENTRIES`]
    /// or two manifests carry the same app ID.
    pub fn new(entries: Vec<CatalogEntry>) -> Result<Self, FormatError> {
        if entries.len() > MAX_CATALOG_ENTRIES {
            return Err(FormatError::InvalidValue {
                field: "entries",
                reason: "too many catalog entries",
            });
        }
        let mut ids = BTreeSet::new();
        for entry in &entries {
            if !ids.insert(entry.manifest.id()) {
                return Err(FormatError::DuplicateAppId(entry.manifest.id().to_owned()));
            }
        }
        let catalog = Self { entries };
        if catalog.to_canonical_bytes().len() > MAX_CATALOG_BYTES {
            return Err(FormatError::DocumentTooLarge {
                maximum: MAX_CATALOG_BYTES,
            });
        }
        Ok(catalog)
    }

    /// Parses strict UTF-8 catalog JSON with caller-supplied reserved IDs.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed structure, entries, package metadata,
    /// duplicate app IDs, or an unsupported format version.
    pub fn parse(json: &[u8], reserved_ids: &[&str]) -> Result<Self, FormatError> {
        let value = parse_document(json, MAX_CATALOG_BYTES)?;
        let object = StrictObject::new(&value, "catalog", &CATALOG_FIELDS)?;
        validate_format(object.value("format_version")?)?;
        let entries = object
            .value("entries")?
            .as_array()
            .ok_or(FormatError::InvalidType("entries"))?;
        if entries.len() > MAX_CATALOG_ENTRIES {
            return Err(FormatError::InvalidValue {
                field: "entries",
                reason: "too many catalog entries",
            });
        }
        let parsed = entries
            .iter()
            .map(|entry| parse_catalog_entry(entry, reserved_ids))
            .collect::<Result<Vec<_>, _>>()?;
        Self::new(parsed)
    }

    /// Parses strict UTF-8 catalog JSON using Cobalt's reserved IDs.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::parse`].
    pub fn parse_public(json: &[u8]) -> Result<Self, FormatError> {
        let catalog = Self::parse(json, public_reserved_app_ids())?;
        for entry in &catalog.entries {
            entry.manifest.ensure_public()?;
        }
        Ok(catalog)
    }

    /// Parses a signed catalog as a reader does.
    ///
    /// The reader's half of [`Manifest::parse_installable`]: one entry naming
    /// a glyph this release has never heard of costs that entry its picture,
    /// not the owner the whole Store.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::parse`], and refuses a catalog with
    /// an entry that asks for shell access.
    pub fn parse_installable(json: &[u8]) -> Result<Self, FormatError> {
        let catalog = Self::parse(json, public_reserved_app_ids())?;
        for entry in &catalog.entries {
            entry.manifest.ensure_installable()?;
        }
        Ok(catalog)
    }

    /// This catalog as runtimes up to 0.3.33 must be given it: every entry
    /// the same but for its glyph, which is [`earlier_glyph`] of its own.
    ///
    /// Those runtimes check a bundle's manifest against its entry byte for
    /// byte, so they could not install an entry whose glyph was changed here.
    /// An entry may only be changed when it already requires
    /// [`FIRST_MARKED_RUNTIME`], which they refuse to install anyway.
    ///
    /// # Errors
    ///
    /// Refuses a glyph no runtime can draw, and a changed entry whose minimum
    /// Cobalt version is earlier than [`FIRST_MARKED_RUNTIME`].
    pub fn for_earlier_runtimes(&self) -> Result<Self, FormatError> {
        let entries = self
            .entries
            .iter()
            .map(|entry| {
                let manifest = entry.manifest.for_earlier_runtimes()?;
                if manifest != entry.manifest
                    && !cobalt_version_at_least(
                        entry.manifest.minimum_cobalt_version(),
                        FIRST_MARKED_RUNTIME,
                    )
                {
                    return Err(FormatError::InvalidValue {
                        field: "glyph",
                        reason: "is drawn only from Cobalt 0.3.34, so the application must \
                                 require it",
                    });
                }
                Ok(CatalogEntry {
                    manifest,
                    ..entry.clone()
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Self::new(entries)
    }

    /// Deterministic compact JSON used for signatures.
    #[must_use]
    pub fn to_canonical_json(&self) -> String {
        let mut out = String::with_capacity(self.entries.len().saturating_mul(640));
        out.push_str("{\"format_version\":1,\"entries\":[");
        for (index, entry) in self.entries.iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            out.push_str("{\"manifest\":");
            write_manifest(&entry.manifest, &mut out);
            out.push_str(",\"package_url\":");
            kobo_json::escape_into(&entry.package_url, &mut out);
            out.push_str(",\"package_sha256\":");
            kobo_json::escape_into(entry.package_sha256.as_str(), &mut out);
            out.push_str(",\"package_bytes\":");
            out.push_str(&entry.package_bytes.to_string());
            out.push('}');
        }
        out.push_str("]}");
        out
    }

    /// Deterministic UTF-8 JSON bytes used for signatures.
    #[must_use]
    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        self.to_canonical_json().into_bytes()
    }

    #[must_use]
    pub fn entries(&self) -> &[CatalogEntry] {
        &self.entries
    }
}

fn parse_catalog_entry(value: &Value, reserved_ids: &[&str]) -> Result<CatalogEntry, FormatError> {
    let object = StrictObject::new(value, "catalog entry", &ENTRY_FIELDS)?;
    CatalogEntry::new(CatalogEntryInput {
        manifest: parse_manifest_value(object.value("manifest")?, reserved_ids)?,
        package_url: string_field(&object, "package_url")?,
        package_sha256: string_field(&object, "package_sha256")?,
        package_bytes: count_field(&object, "package_bytes")?,
    })
}

fn parse_manifest_value(value: &Value, reserved_ids: &[&str]) -> Result<Manifest, FormatError> {
    let object = StrictObject::new(value, "manifest", &MANIFEST_FIELDS)?;
    validate_format(object.value("format_version")?)?;
    Manifest::new(
        ManifestInput {
            id: string_field(&object, "id")?,
            display_name: string_field(&object, "display_name")?,
            short_label: string_field(&object, "short_label")?,
            summary: string_field(&object, "summary")?,
            version: string_field(&object, "version")?,
            minimum_cobalt_version: string_field(&object, "minimum_cobalt_version")?,
            glyph: string_field(&object, "glyph")?,
            capabilities: capability_fields(&object)?,
            binary_sha256: string_field(&object, "binary_sha256")?,
            binary_bytes: count_field(&object, "binary_bytes")?,
        },
        reserved_ids,
    )
}

fn parse_document(json: &[u8], maximum: usize) -> Result<Value, FormatError> {
    if json.len() > maximum {
        return Err(FormatError::DocumentTooLarge { maximum });
    }
    let text = std::str::from_utf8(json).map_err(|_| FormatError::InvalidUtf8)?;
    kobo_json::parse(text).map_err(FormatError::from)
}

struct StrictObject<'a> {
    fields: &'a [(String, Value)],
    name: &'static str,
}

impl<'a> StrictObject<'a> {
    fn new(
        value: &'a Value,
        name: &'static str,
        expected: &[&'static str],
    ) -> Result<Self, FormatError> {
        let Value::Object(fields) = value else {
            return Err(FormatError::ExpectedObject(name));
        };
        let mut seen = BTreeSet::new();
        for (field, _) in fields {
            if !expected.contains(&field.as_str()) {
                return Err(FormatError::UnknownField {
                    object: name,
                    field: field.clone(),
                });
            }
            if !seen.insert(field.as_str()) {
                return Err(FormatError::DuplicateField {
                    object: name,
                    field: field.clone(),
                });
            }
        }
        for field in expected {
            if !seen.contains(field) {
                return Err(FormatError::MissingField {
                    object: name,
                    field,
                });
            }
        }
        Ok(Self { fields, name })
    }

    fn value(&self, key: &'static str) -> Result<&'a Value, FormatError> {
        self.fields
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
            .ok_or(FormatError::MissingField {
                object: self.name,
                field: key,
            })
    }
}

fn string_field(object: &StrictObject<'_>, field: &'static str) -> Result<String, FormatError> {
    object
        .value(field)?
        .as_str()
        .map(str::to_owned)
        .ok_or(FormatError::InvalidType(field))
}

fn count_field(object: &StrictObject<'_>, field: &'static str) -> Result<u64, FormatError> {
    let value = object
        .value(field)?
        .as_i64()
        .ok_or(FormatError::InvalidType(field))?;
    u64::try_from(value).map_err(|_| FormatError::InvalidValue {
        field,
        reason: "must be a positive integer",
    })
}

fn capability_fields(object: &StrictObject<'_>) -> Result<Vec<String>, FormatError> {
    object
        .value("capabilities")?
        .as_array()
        .ok_or(FormatError::InvalidType("capabilities"))?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or(FormatError::InvalidType("capabilities"))
        })
        .collect()
}

fn validate_format(value: &Value) -> Result<(), FormatError> {
    let version = value
        .as_i64()
        .ok_or(FormatError::InvalidType("format_version"))?;
    if u64::try_from(version) == Ok(FORMAT_VERSION) {
        Ok(())
    } else {
        Err(FormatError::UnsupportedFormat(version))
    }
}

fn validate_text(value: &str, field: &'static str, maximum: usize) -> Result<(), FormatError> {
    if value.is_empty() {
        return Err(FormatError::InvalidValue {
            field,
            reason: "must not be empty",
        });
    }
    if value.len() > maximum {
        return Err(FormatError::InvalidValue {
            field,
            reason: "text is too long",
        });
    }
    if value.trim() != value || value.chars().any(char::is_control) {
        return Err(FormatError::InvalidValue {
            field,
            reason: "must be trimmed single-line text",
        });
    }
    Ok(())
}

fn validate_version(value: &str, field: &'static str) -> Result<(), FormatError> {
    validate_text(value, field, MAX_VERSION_BYTES)?;
    if value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'))
    {
        Ok(())
    } else {
        Err(FormatError::InvalidValue {
            field,
            reason: "must be an ASCII version token",
        })
    }
}

fn validate_cobalt_version(value: &str) -> Result<(), FormatError> {
    if parse_cobalt_version(value).is_some() {
        Ok(())
    } else {
        Err(FormatError::InvalidValue {
            field: "minimum_cobalt_version",
            reason: "must be dot-separated numeric components",
        })
    }
}

fn parse_cobalt_version(version: &str) -> Option<Vec<u64>> {
    if version.is_empty() || version.len() > MAX_VERSION_BYTES {
        return None;
    }
    version
        .split('.')
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                None
            } else {
                part.parse::<u64>().ok()
            }
        })
        .collect()
}

fn validate_identifier(
    value: &str,
    field: &'static str,
    maximum: usize,
) -> Result<(), FormatError> {
    if value.is_empty() || value.len() > maximum {
        return Err(FormatError::InvalidValue {
            field,
            reason: "invalid length",
        });
    }
    let bytes = value.as_bytes();
    if !bytes[0].is_ascii_lowercase()
        || bytes.last() == Some(&b'-')
        || bytes.windows(2).any(|pair| pair == b"--")
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
    {
        return Err(FormatError::InvalidValue {
            field,
            reason: "must be a lowercase ASCII identifier",
        });
    }
    Ok(())
}

fn validate_capabilities(names: &[String]) -> Result<Declared, FormatError> {
    if names.len() > MAX_CAPABILITIES {
        return Err(FormatError::InvalidValue {
            field: "capabilities",
            reason: "too many capabilities",
        });
    }
    let mut seen = BTreeSet::new();
    for name in names {
        if name.is_empty() || name.len() > MAX_CAPABILITY_NAME_BYTES {
            return Err(FormatError::InvalidValue {
                field: "capabilities",
                reason: "invalid capability name length",
            });
        }
        if !seen.insert(name.as_str()) {
            return Err(FormatError::InvalidValue {
                field: "capabilities",
                reason: "duplicate capability",
            });
        }
    }
    Declared::parse(names.iter().map(String::as_str)).map_err(FormatError::from)
}

fn validate_count(value: u64, field: &'static str, maximum: u64) -> Result<(), FormatError> {
    if value == 0 || value > maximum {
        Err(FormatError::InvalidValue {
            field,
            reason: "byte count is outside its limit",
        })
    } else {
        Ok(())
    }
}

fn validate_package_url(value: &str) -> Result<(), FormatError> {
    if value.is_empty() || value.len() > MAX_PACKAGE_URL_BYTES || kobo_net::parse(value).is_err() {
        Err(FormatError::InvalidValue {
            field: "package_url",
            reason: "must be a valid bounded HTTPS URL without credentials",
        })
    } else {
        Ok(())
    }
}

fn is_lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn write_manifest(manifest: &Manifest, out: &mut String) {
    out.push_str("{\"format_version\":1,\"id\":");
    kobo_json::escape_into(&manifest.id, out);
    out.push_str(",\"display_name\":");
    kobo_json::escape_into(&manifest.display_name, out);
    out.push_str(",\"short_label\":");
    kobo_json::escape_into(&manifest.short_label, out);
    out.push_str(",\"summary\":");
    kobo_json::escape_into(&manifest.summary, out);
    out.push_str(",\"version\":");
    kobo_json::escape_into(&manifest.version, out);
    out.push_str(",\"minimum_cobalt_version\":");
    kobo_json::escape_into(&manifest.minimum_cobalt_version, out);
    out.push_str(",\"glyph\":");
    kobo_json::escape_into(&manifest.glyph, out);
    out.push_str(",\"capabilities\":[");
    for (index, capability) in manifest.capabilities().enumerate() {
        if index != 0 {
            out.push(',');
        }
        kobo_json::escape_into(capability, out);
    }
    out.push_str("],\"binary_sha256\":");
    kobo_json::escape_into(manifest.binary_sha256.as_str(), out);
    out.push_str(",\"binary_bytes\":");
    out.push_str(&manifest.binary_bytes.to_string());
    out.push('}');
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_net::sha256::hex_digest;

    fn input(id: &str, binary: &[u8]) -> ManifestInput {
        ManifestInput {
            id: id.to_owned(),
            display_name: "Daily Brief".to_owned(),
            short_label: "Brief".to_owned(),
            summary: "A concise daily briefing.".to_owned(),
            version: "1.2.3".to_owned(),
            minimum_cobalt_version: "0.1.9".to_owned(),
            glyph: "clock".to_owned(),
            capabilities: vec![
                "scheduled-wake".to_owned(),
                "network".to_owned(),
                "background-network".to_owned(),
            ],
            binary_sha256: hex_digest(binary),
            binary_bytes: binary.len() as u64,
        }
    }

    fn manifest(id: &str) -> Manifest {
        Manifest::new(input(id, b"binary"), &[]).expect("valid manifest")
    }

    fn entry(id: &str) -> CatalogEntry {
        CatalogEntry::new(CatalogEntryInput {
            manifest: manifest(id),
            package_url: format!("https://apps.example/{id}.cobalt"),
            package_sha256: hex_digest(id.as_bytes()),
            package_bytes: 100,
        })
        .expect("valid entry")
    }

    #[test]
    fn canonical_manifest_round_trip_normalizes_capability_order() {
        let manifest = manifest("daily-brief");
        let json = manifest.to_canonical_json();
        assert_eq!(Manifest::parse(json.as_bytes(), &[]), Ok(manifest));
        assert_eq!(
            json,
            format!(
                concat!(
                    r#"{{"format_version":1,"id":"daily-brief","display_name":"Daily Brief","#,
                    r#""short_label":"Brief","summary":"A concise daily briefing.","version":"1.2.3","#,
                    r#""minimum_cobalt_version":"0.1.9","glyph":"clock","capabilities":["network","#,
                    r#""background-network","scheduled-wake"],"binary_sha256":"{}","binary_bytes":6}}"#
                ),
                hex_digest(b"binary")
            )
        );
        assert_eq!(
            json,
            Manifest::parse(json.as_bytes(), &[])
                .unwrap()
                .to_canonical_json()
        );
    }

    #[test]
    fn public_applications_cannot_request_a_root_shell() {
        let mut requested = input("shell-tool", b"binary");
        requested.capabilities = vec!["shell".to_owned()];
        assert!(matches!(
            Manifest::new_public(requested.clone()),
            Err(FormatError::InvalidValue {
                field: "capabilities",
                ..
            })
        ));

        let manifest = Manifest::new(requested, &[]).expect("generic shell manifest");
        let catalog = Catalog::new(vec![CatalogEntry::new(CatalogEntryInput {
            manifest,
            package_url: "https://apps.example/shell-tool.cobalt-app".to_owned(),
            package_sha256: hex_digest(b"package"),
            package_bytes: 100,
        })
        .expect("entry")])
        .expect("catalog");
        assert!(matches!(
            Catalog::parse_public(&catalog.to_canonical_bytes()),
            Err(FormatError::InvalidValue {
                field: "capabilities",
                ..
            })
        ));
    }

    #[test]
    fn a_shell_request_is_refused_by_a_reader_as_well_as_by_the_publisher() {
        let mut requested = input("shell-tool", b"binary");
        requested.capabilities = vec!["shell".to_owned()];
        let manifest = Manifest::new(requested, &[]).expect("generic shell manifest");
        assert!(Manifest::parse_installable(&manifest.to_canonical_bytes()).is_err());
        let catalog = Catalog::new(vec![CatalogEntry::new(CatalogEntryInput {
            manifest,
            package_url: "https://apps.example/shell-tool.cobalt-app".to_owned(),
            package_sha256: hex_digest(b"package"),
            package_bytes: 100,
        })
        .expect("entry")])
        .expect("catalog");
        assert!(Catalog::parse_installable(&catalog.to_canonical_bytes()).is_err());
    }

    /// The glyph names `is_public_glyph` accepted in 0.3.33, copied from that
    /// release. A runtime that old refuses a catalog over any other name.
    const RELEASED_0_3_33: [&str; 44] = [
        "app",
        "book",
        "note",
        "clock",
        "settings",
        "folder",
        "chart",
        "search",
        "wifi",
        "battery",
        "reader",
        "power",
        "grid",
        "circle",
        "check",
        "terminal",
        "chat",
        "news",
        "rss",
        "light",
        "close",
        "download",
        "bookmark",
        "filter",
        "person",
        "tag",
        "globe",
        "refresh",
        "more",
        "bluetooth",
        "key",
        "magnet",
        "play",
        "pause",
        "rewind30",
        "forward30",
        "volume-down",
        "volume-up",
        "more-vertical",
        "trash",
        "previous",
        "next",
        "plus",
        "headphones",
    ];

    fn marked(id: &str, glyph: &str, minimum: &str) -> CatalogEntry {
        let mut input = input(id, id.as_bytes());
        input.glyph = glyph.to_owned();
        input.minimum_cobalt_version = minimum.to_owned();
        CatalogEntry::new(CatalogEntryInput {
            manifest: Manifest::new(input, &[]).expect("manifest"),
            package_url: format!("https://apps.example/{id}.cobalt-app"),
            package_sha256: hex_digest(id.as_bytes()),
            package_bytes: 100,
        })
        .expect("entry")
    }

    #[test]
    fn the_glyphs_earlier_runtimes_draw_are_exactly_the_ones_0_3_33_shipped_with() {
        for name in RELEASED_0_3_33 {
            assert!(is_earlier_glyph(name), "{name}");
            assert_eq!(earlier_glyph(name), Some(name));
        }
        for (mark, earlier) in MARKS {
            assert!(!RELEASED_0_3_33.contains(&mark), "{mark} was already drawn");
            assert!(!is_earlier_glyph(mark), "{mark}");
            assert!(
                RELEASED_0_3_33.contains(&earlier),
                "{mark} stands in as {earlier}, which 0.3.33 cannot draw"
            );
            assert!(is_public_glyph(mark));
        }
        assert!(!is_public_glyph("a-later-mark"));
        assert_eq!(earlier_glyph("a-later-mark"), None);
    }

    /// A mark can be published, and a name no runtime draws cannot, but a
    /// reader accepts any well-formed name and draws what it can.
    #[test]
    fn a_mark_is_published_and_a_name_no_runtime_draws_is_still_read_by_a_reader() {
        let mut marked = input("backgammon", b"binary");
        marked.glyph = "dice".to_owned();
        assert!(Manifest::new_public(marked.clone()).is_ok());

        marked.glyph = "a-later-mark".to_owned();
        assert!(matches!(
            Manifest::new_public(marked.clone()),
            Err(FormatError::InvalidValue { field: "glyph", .. })
        ));
        let manifest = Manifest::new(marked, &[]).expect("well-formed manifest");
        let bytes = manifest.to_canonical_bytes();
        assert!(Manifest::parse_public(&bytes).is_err());
        assert_eq!(Manifest::parse_installable(&bytes), Ok(manifest.clone()));

        let catalog = Catalog::new(vec![
            entry("brief"),
            CatalogEntry::new(CatalogEntryInput {
                manifest,
                package_url: "https://apps.example/backgammon.cobalt-app".to_owned(),
                package_sha256: hex_digest(b"package"),
                package_bytes: 100,
            })
            .expect("entry"),
        ])
        .expect("catalog");
        let bytes = catalog.to_canonical_bytes();
        assert!(Catalog::parse_public(&bytes).is_err());
        assert_eq!(Catalog::parse_installable(&bytes), Ok(catalog));
    }

    /// The earlier file is read by runtimes that refuse the whole catalog over
    /// one glyph name outside their list, so every entry in it has to be one
    /// of theirs, and nothing else about any entry may differ.
    #[test]
    fn the_earlier_catalog_names_only_glyphs_0_3_33_draws_and_changes_nothing_else() {
        let mut entries = vec![marked("brief", "clock", "0.1.9")];
        for (index, (mark, _)) in MARKS.iter().enumerate() {
            entries.push(marked(&format!("app-{index}"), mark, FIRST_MARKED_RUNTIME));
        }
        let catalog = Catalog::new(entries).expect("catalog");
        let earlier = catalog.for_earlier_runtimes().expect("earlier catalog");
        let bytes = earlier.to_canonical_bytes();

        // Read it as 0.3.33 did: the generic parse, then its allow-list over
        // every entry.
        let read = Catalog::parse(&bytes, public_reserved_app_ids()).expect("parses");
        assert_eq!(read.to_canonical_bytes(), bytes);
        assert_eq!(read.entries().len(), catalog.entries().len());
        for (entry, offered) in catalog.entries().iter().zip(read.entries()) {
            assert!(
                RELEASED_0_3_33.contains(&offered.manifest().glyph()),
                "{} is offered to 0.3.33 as {}",
                entry.manifest().id(),
                offered.manifest().glyph()
            );
            assert_eq!(
                offered.manifest().glyph(),
                earlier_glyph(entry.manifest().glyph()).unwrap()
            );
            assert_eq!(
                Manifest {
                    glyph: entry.manifest().glyph().to_owned(),
                    ..offered.manifest().clone()
                },
                *entry.manifest()
            );
            assert_eq!(offered.package_url(), entry.package_url());
            assert_eq!(offered.package_sha256(), entry.package_sha256());
            assert_eq!(offered.package_bytes(), entry.package_bytes());
            assert!(entry.manifest().is_offered_as(offered.manifest()));
        }
        assert_eq!(read.entries()[0], catalog.entries()[0]);
        assert_eq!(
            catalog.for_earlier_runtimes(),
            catalog.for_earlier_runtimes(),
            "the earlier catalog is a function of the catalog"
        );
    }

    /// Runtimes up to 0.3.33 check a bundle against its entry byte for byte,
    /// so an entry they would try to install must reach them unchanged.
    #[test]
    fn a_mark_on_an_application_earlier_runtimes_would_install_is_refused() {
        let catalog = Catalog::new(vec![marked("backgammon", "dice", "0.3.33")]).expect("catalog");
        assert!(matches!(
            catalog.for_earlier_runtimes(),
            Err(FormatError::InvalidValue { field: "glyph", .. })
        ));
        let unmarked = Catalog::new(vec![marked("brief", "clock", "0.1.9")]).expect("catalog");
        assert_eq!(unmarked.for_earlier_runtimes(), Ok(unmarked));
    }

    #[test]
    fn a_bundle_is_offered_by_its_own_manifest_or_its_earlier_one_and_no_other() {
        let bundle = marked("backgammon", "dice", FIRST_MARKED_RUNTIME)
            .manifest()
            .clone();
        let offered = |glyph: &str| Manifest {
            glyph: glyph.to_owned(),
            ..bundle.clone()
        };
        assert!(bundle.is_offered_as(&bundle));
        assert!(bundle.is_offered_as(&offered("circle")));
        assert!(!bundle.is_offered_as(&offered("grid")));
        assert!(!bundle.is_offered_as(&offered("app")));
        let mut other = offered("circle");
        other.version = "9.9.9".to_owned();
        assert!(!bundle.is_offered_as(&other));
        // The relation runs one way: an entry naming the mark does not offer a
        // bundle signed with the stand-in.
        assert!(!offered("circle").is_offered_as(&bundle));
    }

    #[test]
    fn canonical_catalog_round_trip_is_deterministic() {
        let catalog = Catalog::new(vec![entry("brief"), entry("news")]).expect("catalog");
        let first = catalog.to_canonical_json();
        let second = catalog.to_canonical_json();
        assert_eq!(first, second);
        assert_eq!(Catalog::parse(first.as_bytes(), &[]), Ok(catalog));
    }

    #[test]
    fn catalog_constructor_enforces_the_serialized_size_limit() {
        let entries = (0..MAX_CATALOG_ENTRIES)
            .map(|index| {
                let id = format!("app-{index:03}");
                let manifest = Manifest::new(
                    ManifestInput {
                        id: id.clone(),
                        display_name: "\"".repeat(MAX_DISPLAY_NAME_BYTES),
                        short_label: "\"".repeat(MAX_SHORT_LABEL_BYTES),
                        summary: "\"".repeat(MAX_SUMMARY_BYTES),
                        version: "v".repeat(MAX_VERSION_BYTES),
                        minimum_cobalt_version: "1.1.1.1.1.1.1.1.1.1".to_owned(),
                        glyph: "g".repeat(MAX_GLYPH_BYTES),
                        capabilities: kobo_policy::Capability::ALL
                            .iter()
                            .take(MAX_CAPABILITIES)
                            .map(ToString::to_string)
                            .collect(),
                        binary_sha256: "a".repeat(64),
                        binary_bytes: 1,
                    },
                    &[],
                )
                .expect("maximal manifest");
                let package_url_prefix = format!("https://example.test/{id}/");
                CatalogEntry::new(CatalogEntryInput {
                    manifest,
                    package_url: format!(
                        "{package_url_prefix}{}",
                        "a".repeat(MAX_PACKAGE_URL_BYTES - package_url_prefix.len())
                    ),
                    package_sha256: "b".repeat(64),
                    package_bytes: 1,
                })
                .expect("maximal entry")
            })
            .collect();
        assert!(matches!(
            Catalog::new(entries),
            Err(FormatError::DocumentTooLarge {
                maximum: MAX_CATALOG_BYTES
            })
        ));
    }

    #[test]
    fn minimum_cobalt_versions_use_the_runtime_comparison_grammar() {
        for invalid in ["1..0", "0.2.0-beta", ".2.0", "0.2."] {
            let mut requested = input("version-test", b"binary");
            requested.minimum_cobalt_version = invalid.to_owned();
            assert!(matches!(
                Manifest::new(requested, &[]),
                Err(FormatError::InvalidValue {
                    field: "minimum_cobalt_version",
                    ..
                })
            ));
        }
        assert!(cobalt_version_at_least("0.2.0", "0.1.9"));
        assert!(!cobalt_version_at_least("0.1.8", "0.1.9"));
        assert!(!cobalt_version_at_least("nightly", "0.1.9"));
    }

    #[test]
    fn parser_refuses_unknown_missing_and_duplicate_fields() {
        let json = manifest("brief").to_canonical_json();
        assert!(Manifest::parse(
            json.replace("\"id\":", "\"extra\":0,\"id\":").as_bytes(),
            &[]
        )
        .is_err());
        assert!(Manifest::parse(
            json.replace("\"summary\":\"A concise daily briefing.\",", "")
                .as_bytes(),
            &[]
        )
        .is_err());
        assert!(Manifest::parse(
            json.replace("\"id\":\"brief\",", "\"id\":\"brief\",\"id\":\"other\",")
                .as_bytes(),
            &[]
        )
        .is_err());
    }

    #[test]
    fn parser_refuses_unknown_formats_and_non_utf8() {
        let json = manifest("brief").to_canonical_json();
        assert_eq!(
            Manifest::parse(json.replacen(":1", ":2", 1).as_bytes(), &[]),
            Err(FormatError::UnsupportedFormat(2))
        );
        assert_eq!(Manifest::parse(&[0xff], &[]), Err(FormatError::InvalidUtf8));
    }

    #[test]
    fn ids_are_lowercase_pathless_and_reservable() {
        for id in ["Bad", "two--dashes", "trailing-", "../escape", "a_b"] {
            assert!(Manifest::new(input(id, b"x"), &[]).is_err(), "{id}");
        }
        assert_eq!(
            Manifest::new(input("private", b"x"), &["private"]),
            Err(FormatError::ReservedAppId("private".to_owned()))
        );
        assert!(is_public_reserved_app_id("launcher"));
        assert!(is_public_reserved_app_id("books"));
        assert!(Manifest::new_public(input("launcher", b"x")).is_err());
        assert!(Manifest::new_public(input("books", b"x")).is_err());
    }

    #[test]
    fn an_application_cannot_take_the_name_of_a_record_the_runtime_keeps() {
        // Each of these is a file or folder the runtime writes beside the
        // applications' state folders. Every one is a well-formed identifier,
        // so nothing but the reserved list stands between a published package
        // and the record of that name.
        for id in [
            "accepted-untested",
            "app-link",
            "auto-update",
            "last-update-error",
            "notices",
            "printer",
            "time-zone",
            "touch-calibration",
        ] {
            assert!(
                Manifest::new(input(id, b"x"), &[]).is_ok(),
                "{id} is refused for its shape, so this test proves nothing about it"
            );
            assert_eq!(
                Manifest::new_public(input(id, b"x")),
                Err(FormatError::ReservedAppId(id.to_owned())),
                "{id}"
            );
        }
    }

    #[test]
    fn malformed_digests_and_counts_are_refused() {
        let mut bad = input("brief", b"x");
        bad.binary_sha256 = "A".repeat(64);
        assert!(Manifest::new(bad, &[]).is_err());
        let mut bad = input("brief", b"x");
        bad.binary_bytes = 0;
        assert!(Manifest::new(bad, &[]).is_err());
        let mut bad = input("brief", b"x");
        bad.binary_bytes = MAX_BINARY_BYTES + 1;
        assert!(Manifest::new(bad, &[]).is_err());

        let result = CatalogEntry::new(CatalogEntryInput {
            manifest: manifest("brief"),
            package_url: "https://apps.example/brief".to_owned(),
            package_sha256: "0".repeat(63),
            package_bytes: 1,
        });
        assert!(result.is_err());
    }

    #[test]
    fn malformed_urls_are_refused() {
        for url in [
            "http://apps.example/a",
            "https://",
            "https://user:password@apps.example/a",
            "not a url",
        ] {
            let result = CatalogEntry::new(CatalogEntryInput {
                manifest: manifest("brief"),
                package_url: url.to_owned(),
                package_sha256: "a".repeat(64),
                package_bytes: 1,
            });
            assert!(result.is_err(), "{url}");
        }
    }

    #[test]
    fn unknown_duplicate_and_incomplete_capabilities_are_refused() {
        let mut bad = input("brief", b"x");
        bad.capabilities = vec!["sudo".to_owned()];
        assert!(Manifest::new(bad, &[]).is_err());
        let mut bad = input("brief", b"x");
        bad.capabilities = vec!["network".to_owned(), "network".to_owned()];
        assert!(Manifest::new(bad, &[]).is_err());
        let mut bad = input("brief", b"x");
        bad.capabilities = vec!["background-network".to_owned()];
        assert!(Manifest::new(bad, &[]).is_err());
    }

    #[test]
    fn duplicate_catalog_ids_are_refused() {
        assert_eq!(
            Catalog::new(vec![entry("brief"), entry("brief")]),
            Err(FormatError::DuplicateAppId("brief".to_owned()))
        );
    }

    #[test]
    fn oversized_fields_lists_documents_and_counts_are_refused() {
        let mut bad = input("brief", b"x");
        bad.summary = "x".repeat(MAX_SUMMARY_BYTES + 1);
        assert!(Manifest::new(bad, &[]).is_err());
        let mut bad = input("brief", b"x");
        bad.capabilities = vec!["network".to_owned(); MAX_CAPABILITIES + 1];
        assert!(Manifest::new(bad, &[]).is_err());
        assert_eq!(
            Manifest::parse(&vec![b' '; MAX_MANIFEST_BYTES + 1], &[]),
            Err(FormatError::DocumentTooLarge {
                maximum: MAX_MANIFEST_BYTES
            })
        );
        assert!(Catalog::new(vec![entry("brief"); MAX_CATALOG_ENTRIES + 1]).is_err());
        let result = CatalogEntry::new(CatalogEntryInput {
            manifest: manifest("brief"),
            package_url: "https://apps.example/a".to_owned(),
            package_sha256: "a".repeat(64),
            package_bytes: MAX_PACKAGE_BYTES + 1,
        });
        assert!(result.is_err());
    }
}
