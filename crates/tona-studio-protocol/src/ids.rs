use core::fmt;

use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct ClientSeq(pub u64);

impl ClientSeq {
    #[inline]
    #[must_use]
    pub const fn new(val: u64) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl From<u64> for ClientSeq {
    #[inline]
    fn from(v: u64) -> Self {
        Self(v)
    }
}

impl From<ClientSeq> for u64 {
    #[inline]
    fn from(v: ClientSeq) -> Self {
        v.0
    }
}

impl fmt::Display for ClientSeq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct Rev(pub u64);

impl Rev {
    #[inline]
    #[must_use]
    pub const fn new(val: u64) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl From<u64> for Rev {
    #[inline]
    fn from(v: u64) -> Self {
        Self(v)
    }
}

impl From<Rev> for u64 {
    #[inline]
    fn from(v: Rev) -> Self {
        v.0
    }
}

impl fmt::Display for Rev {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct SliceVersion(pub u64);

impl SliceVersion {
    #[inline]
    #[must_use]
    pub const fn new(val: u64) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl From<u64> for SliceVersion {
    #[inline]
    fn from(v: u64) -> Self {
        Self(v)
    }
}

impl From<SliceVersion> for u64 {
    #[inline]
    fn from(v: SliceVersion) -> Self {
        v.0
    }
}

impl fmt::Display for SliceVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct TrackId(pub u32);

impl TrackId {
    #[inline]
    #[must_use]
    pub const fn new(val: u32) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl From<u32> for TrackId {
    #[inline]
    fn from(v: u32) -> Self {
        Self(v)
    }
}

impl From<TrackId> for u32 {
    #[inline]
    fn from(v: TrackId) -> Self {
        v.0
    }
}

impl fmt::Display for TrackId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct ClipId(pub u32);

impl ClipId {
    #[inline]
    #[must_use]
    pub const fn new(val: u32) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl From<u32> for ClipId {
    #[inline]
    fn from(v: u32) -> Self {
        Self(v)
    }
}

impl From<ClipId> for u32 {
    #[inline]
    fn from(v: ClipId) -> Self {
        v.0
    }
}

impl fmt::Display for ClipId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct DeviceId(pub u32);

impl DeviceId {
    #[inline]
    #[must_use]
    pub const fn new(val: u32) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl From<u32> for DeviceId {
    #[inline]
    fn from(v: u32) -> Self {
        Self(v)
    }
}

impl From<DeviceId> for u32 {
    #[inline]
    fn from(v: DeviceId) -> Self {
        v.0
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct NodeId(pub u32);

impl NodeId {
    #[inline]
    #[must_use]
    pub const fn new(val: u32) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl From<u32> for NodeId {
    #[inline]
    fn from(v: u32) -> Self {
        Self(v)
    }
}

impl From<NodeId> for u32 {
    #[inline]
    fn from(v: NodeId) -> Self {
        v.0
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct ParamId(pub u16);

impl ParamId {
    #[inline]
    #[must_use]
    pub const fn new(val: u16) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }
}

impl From<u16> for ParamId {
    #[inline]
    fn from(v: u16) -> Self {
        Self(v)
    }
}

impl From<ParamId> for u16 {
    #[inline]
    fn from(v: ParamId) -> Self {
        v.0
    }
}

impl fmt::Display for ParamId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct MarkerId(pub u32);

impl MarkerId {
    #[inline]
    #[must_use]
    pub const fn new(val: u32) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl From<u32> for MarkerId {
    #[inline]
    fn from(v: u32) -> Self {
        Self(v)
    }
}

impl From<MarkerId> for u32 {
    #[inline]
    fn from(v: MarkerId) -> Self {
        v.0
    }
}

impl fmt::Display for MarkerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct SectionId(pub u32);

impl SectionId {
    #[inline]
    #[must_use]
    pub const fn new(val: u32) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl From<u32> for SectionId {
    #[inline]
    fn from(v: u32) -> Self {
        Self(v)
    }
}

impl From<SectionId> for u32 {
    #[inline]
    fn from(v: SectionId) -> Self {
        v.0
    }
}

impl fmt::Display for SectionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct NoteId(pub u32);

impl NoteId {
    #[inline]
    #[must_use]
    pub const fn new(val: u32) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl From<u32> for NoteId {
    #[inline]
    fn from(v: u32) -> Self {
        Self(v)
    }
}

impl From<NoteId> for u32 {
    #[inline]
    fn from(v: NoteId) -> Self {
        v.0
    }
}

impl fmt::Display for NoteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct OpId(pub u128);

impl OpId {
    #[inline]
    #[must_use]
    pub const fn new(val: u128) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> u128 {
        self.0
    }
}

impl From<u128> for OpId {
    #[inline]
    fn from(v: u128) -> Self {
        Self(v)
    }
}

impl From<OpId> for u128 {
    #[inline]
    fn from(v: OpId) -> Self {
        v.0
    }
}

impl fmt::Display for OpId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct Beat(pub f64);

impl Beat {
    #[inline]
    #[must_use]
    pub const fn new(val: f64) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

impl From<f64> for Beat {
    #[inline]
    fn from(v: f64) -> Self {
        Self(v)
    }
}

impl From<Beat> for f64 {
    #[inline]
    fn from(v: Beat) -> Self {
        v.0
    }
}

impl fmt::Display for Beat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct Db(pub f32);

impl Db {
    #[inline]
    #[must_use]
    pub const fn new(val: f32) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> f32 {
        self.0
    }
}

impl From<f32> for Db {
    #[inline]
    fn from(v: f32) -> Self {
        Self(v)
    }
}

impl From<Db> for f32 {
    #[inline]
    fn from(v: Db) -> Self {
        v.0
    }
}

impl fmt::Display for Db {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct Pan(pub f32);

impl Pan {
    #[inline]
    #[must_use]
    pub const fn new(val: f32) -> Self {
        Self(val)
    }

    #[inline]
    #[must_use]
    pub const fn get(self) -> f32 {
        self.0
    }
}

impl From<f32> for Pan {
    #[inline]
    fn from(v: f32) -> Self {
        Self(v)
    }
}

impl From<Pan> for f32 {
    #[inline]
    fn from(v: Pan) -> Self {
        v.0
    }
}

impl fmt::Display for Pan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
