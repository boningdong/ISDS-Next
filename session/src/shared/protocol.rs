use crate::json::{object, string_enum};
use isds_acquisition::Settings;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Observer,
    Operator,
    Ai,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    Running,
    Timeout,
    Disconnected,
    ShortTransfer,
    Capture,
    InvalidFrame,
    Worker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rejection {
    Unavailable,
    Expired,
    Foreign,
    Denied,
    StaleControl,
    StaleRevision,
    Pending,
    UnsupportedSettings,
    Failed,
    Exhausted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub channels: Vec<u8>,
    pub rates_hz: Vec<u32>,
    pub min_samples: usize,
    pub max_samples: usize,
}

impl Capabilities {
    pub fn supports(&self, settings: Settings) -> bool {
        self.rates_hz.contains(&settings.rate_hz)
            && (self.min_samples..=self.max_samples).contains(&settings.samples_per_channel)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub instance: u64,
    #[serde(deserialize_with = "object")]
    pub capabilities: Capabilities,
    pub peer: u64,
    /// Zero means operator writes are available. Otherwise this is the exclusive AI peer.
    pub controller: u64,
    pub epoch: u64,
    pub revision: u64,
    pub rate_hz: u32,
    pub samples_per_channel: usize,
    pub pending: bool,
    /// Both numbers are zero until the first publication.
    pub oldest: u64,
    pub latest: u64,
    pub latest_revision: u64,
    #[serde(deserialize_with = "string_enum")]
    pub fault: Fault,
}

impl Snapshot {
    pub fn settings(&self) -> Settings {
        Settings {
            rate_hz: self.rate_hz,
            samples_per_channel: self.samples_per_channel,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Op {
    Join,
    Inspect,
    Claim,
    Release,
    Reclaim,
    Configure,
    Latest,
    Exact,
    DisplayLatest,
    DisplayExact,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Join {
    #[serde(deserialize_with = "string_enum")]
    pub role: Role,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Epoch {
    pub epoch: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Change {
    pub epoch: u64,
    pub revision: u64,
    pub rate_hz: u32,
    pub samples_per_channel: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Exact {
    pub number: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Empty {}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Request {
    Join(#[serde(deserialize_with = "object")] Join),
    Inspect(#[serde(deserialize_with = "object")] Empty),
    Claim(#[serde(deserialize_with = "object")] Epoch),
    Release(#[serde(deserialize_with = "object")] Epoch),
    Reclaim(#[serde(deserialize_with = "object")] Epoch),
    Configure(#[serde(deserialize_with = "object")] Change),
    Latest(#[serde(deserialize_with = "object")] Empty),
    Exact(#[serde(deserialize_with = "object")] Exact),
    DisplayLatest(#[serde(deserialize_with = "object")] Empty),
    DisplayExact(#[serde(deserialize_with = "object")] Exact),
}

impl Request {
    pub fn op(&self) -> Op {
        match self {
            Self::Join(_) => Op::Join,
            Self::Inspect(_) => Op::Inspect,
            Self::Claim(_) => Op::Claim,
            Self::Release(_) => Op::Release,
            Self::Reclaim(_) => Op::Reclaim,
            Self::Configure(_) => Op::Configure,
            Self::Latest(_) => Op::Latest,
            Self::Exact(_) => Op::Exact,
            Self::DisplayLatest(_) => Op::DisplayLatest,
            Self::DisplayExact(_) => Op::DisplayExact,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Header {
    /// IEEE-754 bits of (step, intercept) in channel order, display requests only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scales: Option<[[u64; 2]; 2]>,
    pub number: u64,
    pub revision: u64,
    pub bytes: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Refusal {
    #[serde(deserialize_with = "string_enum")]
    pub reason: Rejection,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    State(#[serde(deserialize_with = "object")] Snapshot),
    Capture(#[serde(deserialize_with = "object")] Header),
    Rejected(#[serde(deserialize_with = "object")] Refusal),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    #[serde(deserialize_with = "string_enum")]
    pub op: Op,
    pub outcome: Outcome,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Payload {
    Request(Request),
    Reply(#[serde(deserialize_with = "object")] Reply),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Envelope {
    pub api: u32,
    pub payload: Payload,
}
