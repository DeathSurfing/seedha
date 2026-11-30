//! The request-driven call plan.
//!
//! System 1 is the fast reflex layer. In the live line it is a small local
//! model call that reads the request and returns a validated intent, service,
//! and company; this module owns the validated schema and the plan it builds.
//! The deterministic scorer in [`route`] is the safety fallback when the model
//! is unreachable or returns an invalid draft; it never silently maps an
//! unseen request to the broadband outage plan.

use std::collections::BTreeMap;

use seedha_line_protocol::{CallerBrief, ReferenceCheck, RoleBrief, ToolGate, ToolPlan};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenarioId {
    BroadbandOutage,
    CancelBroadband,
    NewConnection,
    NewConnectionStatus,
    PlanChange,
    BillingDispute,
    DuplicateBill,
    ComplaintStatus,
    EngineerVisit,
    DthNoSignal,
    MobileNoSignal,
    MobileDataSlow,
    MobilePort,
    AddressChange,
    AppLogin,
    SlowSpeed,
    GenericSupport,
}

impl ScenarioId {
    pub const ALL: [Self; 17] = [
        Self::BroadbandOutage,
        Self::CancelBroadband,
        Self::NewConnection,
        Self::NewConnectionStatus,
        Self::PlanChange,
        Self::BillingDispute,
        Self::DuplicateBill,
        Self::ComplaintStatus,
        Self::EngineerVisit,
        Self::DthNoSignal,
        Self::MobileNoSignal,
        Self::MobileDataSlow,
        Self::MobilePort,
        Self::AddressChange,
        Self::AppLogin,
        Self::SlowSpeed,
        Self::GenericSupport,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BroadbandOutage => "broadband_outage",
            Self::CancelBroadband => "cancel_broadband",
            Self::NewConnection => "new_connection",
            Self::NewConnectionStatus => "new_connection_status",
            Self::PlanChange => "plan_change",
            Self::BillingDispute => "billing_dispute",
            Self::DuplicateBill => "duplicate_bill",
            Self::ComplaintStatus => "complaint_status",
            Self::EngineerVisit => "engineer_visit",
            Self::DthNoSignal => "dth_no_signal",
            Self::MobileNoSignal => "mobile_no_signal",
            Self::MobileDataSlow => "mobile_data_slow",
            Self::MobilePort => "mobile_port",
            Self::AddressChange => "address_change",
            Self::AppLogin => "app_login",
            Self::SlowSpeed => "slow_speed",
            Self::GenericSupport => "generic_support",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::BroadbandOutage => "Broadband outage",
            Self::CancelBroadband => "Cancel service",
            Self::NewConnection => "New connection",
            Self::NewConnectionStatus => "New connection status",
            Self::PlanChange => "Plan change",
            Self::BillingDispute => "Billing dispute",
            Self::DuplicateBill => "Duplicate bill",
            Self::ComplaintStatus => "Complaint status",
            Self::EngineerVisit => "Engineer visit",
            Self::DthNoSignal => "DTH no signal",
            Self::MobileNoSignal => "Mobile no signal",
            Self::MobileDataSlow => "Slow mobile data",
            Self::MobilePort => "Mobile port",
            Self::AddressChange => "Address change",
            Self::AppLogin => "App login",
            Self::SlowSpeed => "Slow broadband",
            Self::GenericSupport => "Generic customer care",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|id| id.as_str().eq_ignore_ascii_case(key.trim()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IvrStep {
    /// The menu this step presses in: root, technical, retention, sales,
    /// billing, complaint.
    pub menu: String,
    /// A recorded clip id when one exists for the exact menu.
    pub clip: String,
    /// Generated menu text when no recorded clip fits. Empty means read the
    /// recorded clip's own transcript.
    pub text: String,
    pub digit: char,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LosingLeg {
    pub leg: String,
    pub department: String,
    pub channel: String,
    pub wait_s: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutcomeReference {
    pub label: String,
    pub tool: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutcomePlan {
    pub label: String,
    pub reference_tool: String,
    pub reference_key: String,
    pub detail_tool: Option<String>,
    pub detail_keys: Vec<String>,
    pub fallback_ref: String,
    pub follow_up: String,
    pub additional_references: Vec<OutcomeReference>,
    /// Every tool that must return before the call can close. The broadband
    /// plan needs the complaint, the visit, and the credit.
    pub required_tools: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BargePlan {
    pub care_line: String,
    pub caller_line: String,
    /// The caller's interjection before the plan's outcome tools have returned.
    /// The detail question would name a fact the care cannot have yet.
    #[serde(default)]
    pub caller_line_early: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallPlan {
    pub id: ScenarioId,
    pub company: String,
    pub request: String,
    pub assessment: String,
    pub caller: CallerBrief,
    pub route: Vec<IvrStep>,
    pub losing_legs: Vec<LosingLeg>,
    pub legs: Vec<RoleBrief>,
    pub outcome: OutcomePlan,
    pub barge: Option<BargePlan>,
}

impl CallPlan {
    pub fn department(&self) -> &str {
        self.legs
            .last()
            .map(|leg| leg.department.as_str())
            .unwrap_or("customer care")
    }

    /// The leg a transfer is headed to, matched by department or key. The line
    /// never trusts a free-form department from the agent; it must resolve to
    /// one of the plan's roles.
    pub fn leg_for_transfer(&self, department: &str) -> Option<&RoleBrief> {
        let wanted = department.trim().to_lowercase();
        self.legs
            .iter()
            .find(|leg| leg.department.to_lowercase() == wanted || leg.key.to_lowercase() == wanted)
    }
}

/// The validated draft the System 1 model returns. Every field is a string so
/// one bad value cannot reject the whole plan; the builder validates it and
/// falls back to the deterministic scorer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanDraft {
    #[serde(default)]
    pub company: String,
    #[serde(default)]
    pub service: String,
    #[serde(default)]
    pub intent: String,
    #[serde(default)]
    pub confidence: f32,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub unclear: bool,
    #[serde(default)]
    pub route: Vec<DraftRouteStep>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DraftRouteStep {
    #[serde(default)]
    pub menu: String,
    #[serde(default)]
    pub digit: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Broadband,
    Mobile,
    Dth,
    Landline,
    Generic,
}

impl Service {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Broadband => "broadband",
            Self::Mobile => "mobile",
            Self::Dth => "dth",
            Self::Landline => "landline",
            Self::Generic => "account",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_lowercase().as_str() {
            "broadband" | "internet" | "wifi" | "fiber" => Some(Self::Broadband),
            "mobile" | "sim" | "phone" => Some(Self::Mobile),
            "dth" | "tv" | "television" => Some(Self::Dth),
            "landline" => Some(Self::Landline),
            "generic" | "account" | "" => None,
            _ => None,
        }
    }

    fn from_request(request: &str) -> Option<Self> {
        let lower = request.to_lowercase();
        if [
            "dth",
            "set-top",
            "set top",
            "dish",
            "digital tv",
            "tatasky",
            "tata sky",
        ]
        .iter()
        .any(|word| lower.contains(word))
        {
            return Some(Self::Dth);
        }
        if ["mobile", "sim card", "prepaid", "postpaid"]
            .iter()
            .any(|word| lower.contains(word))
        {
            return Some(Self::Mobile);
        }
        if lower.contains("landline") {
            return Some(Self::Landline);
        }
        if ["broadband", "internet", "wifi", "fiber", "router"]
            .iter()
            .any(|word| lower.contains(word))
        {
            return Some(Self::Broadband);
        }
        None
    }
}

const CUSTOMER_NAME: &str = "Ravi Kumar";
const REGISTERED_MOBILE: &str = "98123 45678";
const REGISTERED_MOBILE_DIGITS: &str = "9812345678";

/// The deterministic safety router. Weighted word features; an unseen request
/// becomes the generic customer-care plan, never the broadband outage plan.
pub fn route(request: &str) -> CallPlan {
    let company = detect_company(request).unwrap_or_else(|| "Airtel".to_string());
    let id = settle_intent(scorer_intent(request), request);
    let service = service_for(id, request);
    build_plan(id, &company, service, request, &[], None, None)
}

/// Build a plan from the model's validated draft. The request still wins on the
/// company name when it names one, so a model hallucination cannot answer a Jio
/// request as Airtel. The request also wins on an intent it plainly names: a
/// model that calls an upgrade a new connection cannot send the caller to sales.
pub fn plan_from_draft(request: &str, draft: &PlanDraft) -> CallPlan {
    // Only a company the request names is authoritative. A model that infers
    // "Jio" from an unnamed request cannot answer a different carrier's caller.
    let company = detect_company(request).unwrap_or_else(|| "Airtel".to_string());
    let scored = scorer_intent(request);
    let id = if draft.unclear {
        if scored == ScenarioId::GenericSupport {
            ScenarioId::GenericSupport
        } else {
            scored
        }
    } else {
        let model_id = ScenarioId::from_key(&draft.intent).unwrap_or(scored);
        if is_plan_change_request(request)
            && !matches!(
                model_id,
                ScenarioId::PlanChange | ScenarioId::CancelBroadband | ScenarioId::BillingDispute
            )
        {
            ScenarioId::PlanChange
        } else if request_supports(model_id, request) {
            model_id
        } else {
            scored
        }
    };
    // A generic draft is accepted only when the request supports no named
    // intent. A model that gives up on a clear cancellation or speed request
    // must not hide the plan the request plainly supports.
    let id = if id == ScenarioId::GenericSupport
        && scored != ScenarioId::GenericSupport
        && request_supports(scored, request)
    {
        scored
    } else {
        id
    };
    // The request's service wins over the model's. A mobile fault cannot be
    // built as a DTH or a broadband Wi-Fi plan, and an intent that only exists
    // for one service falls back to generic care rather than a wrong one.
    let id = settle_intent(id, request);
    let service = if id == ScenarioId::GenericSupport {
        // The generic plan may use the service the request names, never a
        // service the model invented for a request that names none.
        Service::from_request(request).unwrap_or(Service::Generic)
    } else {
        match Service::from_request(request) {
            Some(named) if service_compatible(id, named) => named,
            _ => Service::from_key(&draft.service)
                .filter(|service| *service != Service::Generic && service_compatible(id, *service))
                .unwrap_or_else(|| service_for(id, request)),
        }
    };
    let reason = if draft.reason.trim().is_empty() {
        None
    } else {
        Some(draft.reason.trim())
    };
    build_plan(
        id,
        &company,
        service,
        request,
        &draft.route,
        reason,
        Some(draft.confidence),
    )
}

fn scorer_intent(request: &str) -> ScenarioId {
    let lower = request.to_lowercase();
    if score(&lower, CANCEL_WORDS) >= 6 && !has_word(&lower, "port") {
        return ScenarioId::CancelBroadband;
    }
    if score(&lower, NEW_STATUS_WORDS) >= 12 {
        return ScenarioId::NewConnectionStatus;
    }
    let service = Service::from_request(request);
    let scores = [
        (ScenarioId::AddressChange, score(&lower, ADDRESS_WORDS)),
        (ScenarioId::MobilePort, score(&lower, PORT_WORDS)),
        (ScenarioId::PlanChange, score(&lower, PLAN_CHANGE_WORDS)),
        (ScenarioId::DuplicateBill, score(&lower, DUPLICATE_WORDS)),
        (ScenarioId::AppLogin, score(&lower, APP_WORDS)),
        (ScenarioId::BillingDispute, score(&lower, BILLING_WORDS)),
        (ScenarioId::ComplaintStatus, score(&lower, STATUS_WORDS)),
        (ScenarioId::DthNoSignal, score(&lower, DTH_WORDS)),
        (
            ScenarioId::MobileNoSignal,
            score(&lower, MOBILE_SIGNAL_WORDS),
        ),
        (ScenarioId::MobileDataSlow, score(&lower, MOBILE_DATA_WORDS)),
        (ScenarioId::SlowSpeed, score(&lower, SLOW_WORDS)),
        (ScenarioId::EngineerVisit, score(&lower, VISIT_WORDS)),
        (ScenarioId::NewConnection, score(&lower, NEW_WORDS)),
        (ScenarioId::BroadbandOutage, score(&lower, OUTAGE_WORDS)),
    ];
    scores
        .iter()
        .copied()
        .filter(|(_, value)| *value > 0)
        .filter(|(id, _)| match service {
            Some(service) => service_compatible(*id, service),
            None => true,
        })
        .max_by_key(|(_, value)| *value)
        .map(|(id, _)| id)
        .unwrap_or(ScenarioId::GenericSupport)
}

/// A plan whose builder hardcodes one service is only valid for that service.
/// The request may name a company the model guessed wrong; it may not name a
/// service the plan cannot serve.
fn service_compatible(id: ScenarioId, service: Service) -> bool {
    match id {
        ScenarioId::BroadbandOutage | ScenarioId::SlowSpeed | ScenarioId::PlanChange => {
            service == Service::Broadband
        }
        ScenarioId::DthNoSignal => service == Service::Dth,
        ScenarioId::MobileNoSignal
        | ScenarioId::MobileDataSlow
        | ScenarioId::MobilePort
        | ScenarioId::AppLogin => service == Service::Mobile,
        ScenarioId::NewConnection => matches!(service, Service::Broadband | Service::Dth),
        _ => service != Service::Generic,
    }
}

/// The request's named service outranks the model's choice. An intent the
/// service cannot support becomes the deterministic scorer's compatible plan,
/// or generic care when the request supports no other named intent.
fn settle_intent(id: ScenarioId, request: &str) -> ScenarioId {
    match Service::from_request(request) {
        Some(service) if !service_compatible(id, service) => scorer_intent(request),
        _ => id,
    }
}

/// A valid model intent is accepted only when the request bears it out. The
/// word lists are the same features the deterministic scorer uses, so a request
/// the model cannot support falls back to a request-supported plan.
fn request_supports(id: ScenarioId, request: &str) -> bool {
    let lower = request.to_lowercase();
    let service = Service::from_request(request);
    let serves = |id: ScenarioId| match service {
        Some(service) => service_compatible(id, service),
        None => true,
    };
    match id {
        ScenarioId::BroadbandOutage => score(&lower, OUTAGE_WORDS) >= 5 && serves(id),
        ScenarioId::CancelBroadband => {
            score(&lower, CANCEL_WORDS) >= 6 && !has_word(&lower, "port")
        }
        ScenarioId::NewConnection => score(&lower, NEW_WORDS) >= 4 && serves(id),
        ScenarioId::NewConnectionStatus => score(&lower, NEW_STATUS_WORDS) >= 12,
        ScenarioId::PlanChange => score(&lower, PLAN_CHANGE_WORDS) >= 6 && serves(id),
        ScenarioId::BillingDispute => score(&lower, BILLING_WORDS) > 0,
        ScenarioId::DuplicateBill => score(&lower, DUPLICATE_WORDS) > 0,
        ScenarioId::ComplaintStatus => score(&lower, STATUS_WORDS) > 0,
        // An explicit engineer or repair request is a visit, not a speed-only
        // request, even when the line is also slow.
        ScenarioId::SlowSpeed => {
            score(&lower, SLOW_WORDS) >= 5 && score(&lower, VISIT_REQUEST_WORDS) < 5 && serves(id)
        }
        // A slow line is not a visit request on its own. The model must see an
        // explicit engineer or repair request, not just the word "slow".
        ScenarioId::EngineerVisit => score(&lower, VISIT_REQUEST_WORDS) >= 5,
        ScenarioId::DthNoSignal => score(&lower, DTH_WORDS) > 0 && service == Some(Service::Dth),
        ScenarioId::MobileNoSignal => {
            score(&lower, MOBILE_SIGNAL_WORDS) >= 5 && service == Some(Service::Mobile)
        }
        ScenarioId::MobileDataSlow => {
            score(&lower, MOBILE_DATA_WORDS) >= 5 && service == Some(Service::Mobile)
        }
        ScenarioId::MobilePort => score(&lower, PORT_WORDS) > 0,
        ScenarioId::AddressChange => score(&lower, ADDRESS_WORDS) > 0,
        ScenarioId::AppLogin => score(&lower, APP_WORDS) > 0,
        ScenarioId::GenericSupport => true,
    }
}

fn is_plan_change_request(request: &str) -> bool {
    score(&request.to_lowercase(), PLAN_CHANGE_WORDS) >= 6
}

fn is_downgrade_request(request: &str) -> bool {
    let lower = request.to_lowercase();
    [
        "downgrade",
        "cheaper",
        "lower plan",
        "lower-speed",
        "lower speed",
    ]
    .iter()
    .any(|word| has_word(&lower, word))
}

fn wants_credit(request: &str) -> bool {
    let lower = request.to_lowercase();
    [
        "credit",
        "refund",
        "compensation",
        "waive",
        "waiver",
        "money back",
        "bill adjustment",
    ]
    .iter()
    .any(|word| has_word(&lower, word))
}

const CANCEL_WORDS: &[(&str, u32)] = &[
    ("cancel", 6),
    ("cancel my subscription", 9),
    ("cancel the subscription", 9),
    ("subscription", 3),
    ("terminate", 6),
    ("close my account", 6),
    ("close my connection", 6),
    ("close my service", 6),
    ("stop my service", 5),
    ("stop my connection", 5),
    ("surrender", 5),
    ("give notice", 5),
    ("moving out", 4),
    ("no longer need", 4),
    ("disconnect my connection", 6),
    ("disconnect my service", 6),
    ("disconnect my broadband", 6),
    ("disconnect my internet", 6),
    ("disconnect my wifi", 6),
    ("disconnect the connection", 6),
    ("disconnect the service", 6),
    ("disconnect the broadband", 6),
];

const PLAN_CHANGE_WORDS: &[(&str, u32)] = &[
    ("upgrade", 8),
    ("upgrade my", 9),
    ("plan change", 10),
    ("change my plan", 10),
    ("change the plan", 10),
    ("change my broadband plan", 10),
    ("change my dth plan", 10),
    ("change my subscription", 9),
    ("higher speed", 8),
    ("higher-speed", 8),
    ("faster plan", 8),
    ("faster speed", 8),
    ("speed upgrade", 10),
    ("upgrade to a higher", 10),
    ("want a faster", 8),
    ("move to a higher", 8),
    ("downgrade", 8),
    ("downgrade my", 9),
    ("downgrade the", 9),
    ("cheaper", 6),
    ("cheaper plan", 8),
    ("lower plan", 8),
    ("lower speed", 7),
    ("lower-speed", 7),
    ("reduce my plan", 8),
    ("reduce the plan", 8),
];

const NEW_STATUS_WORDS: &[(&str, u32)] = &[
    ("status of my new connection", 20),
    ("status of the new connection", 20),
    ("new connection status", 20),
    ("status of my installation", 16),
    ("installation status", 16),
    ("status of my order", 14),
    ("order status", 14),
    ("where is my installation", 14),
    ("when will my connection", 12),
];

const NEW_WORDS: &[(&str, u32)] = &[
    ("new connection", 7),
    ("new broadband", 6),
    ("new wifi", 5),
    ("new internet", 5),
    ("new flat", 5),
    ("new home", 5),
    ("new dth", 7),
    ("new", 4),
    ("connection", 3),
    ("install", 4),
    ("available", 2),
    ("plans", 2),
    ("take a new", 4),
    ("install a new", 4),
    ("get a new", 3),
    ("fresh connection", 6),
    ("shift my connection", 4),
    ("relocate", 3),
];

const BILLING_WORDS: &[(&str, u32)] = &[
    ("billing dispute", 7),
    ("billing", 4),
    ("dispute", 6),
    ("extra charge", 6),
    ("overcharged", 6),
    ("wrong bill", 6),
    ("charged twice", 6),
    ("duplicate charge", 6),
    ("refund", 4),
    ("bill is wrong", 5),
    ("bill is higher", 7),
    ("bill is too high", 7),
    ("bill is high", 6),
    ("bill too high", 6),
    ("higher than the plan", 7),
    ("too high", 5),
    ("my bill", 4),
    ("the bill", 3),
    ("bill", 2),
    ("charges", 4),
    ("extra amount", 5),
    ("charged extra", 5),
];

const DUPLICATE_WORDS: &[(&str, u32)] = &[
    ("duplicate bill", 9),
    ("copy of the bill", 9),
    ("copy of my bill", 9),
    ("another copy", 7),
    ("send me the bill", 6),
    ("bill copy", 8),
    ("duplicate copy", 8),
];

const STATUS_WORDS: &[(&str, u32)] = &[
    ("complaint status", 8),
    ("status of my complaint", 8),
    ("status of the complaint", 7),
    ("complaint number", 5),
    ("complaint id", 4),
    ("update on my complaint", 7),
    ("what happened to my complaint", 7),
    ("raised a complaint", 5),
    ("complaint last week", 4),
    ("track my complaint", 6),
];

const VISIT_WORDS: &[(&str, u32)] = &[
    ("book an engineer", 8),
    ("send an engineer", 8),
    ("engineer visit", 8),
    ("technician", 5),
    ("visit", 3),
    ("slow", 4),
    ("speed", 3),
    ("intermittent", 4),
    ("check my line", 4),
    ("book a visit", 6),
    ("repaired", 5),
    ("repair", 4),
    ("dead", 3),
];

/// A visit is accepted from the model only on an explicit engineer or repair
/// request. The word "slow" belongs to the slow-speed plan, not to a visit.
const VISIT_REQUEST_WORDS: &[(&str, u32)] = &[
    ("book an engineer", 8),
    ("send an engineer", 8),
    ("engineer visit", 8),
    ("technician", 5),
    ("visit", 3),
    ("book a visit", 6),
    ("check my line", 4),
    ("repaired", 5),
    ("repair", 4),
    ("dead", 3),
];

const SLOW_WORDS: &[(&str, u32)] = &[
    ("slow", 5),
    ("slow speed", 9),
    ("slow internet", 8),
    ("slow wifi", 8),
    ("slow broadband", 8),
    ("slow connection", 8),
    ("low speed", 8),
    ("speed is low", 8),
    ("speed test", 7),
    ("speed drops", 7),
    ("not getting the speed", 8),
    ("keeps buffering", 6),
    ("buffering", 5),
];

const MOBILE_SIGNAL_WORDS: &[(&str, u32)] = &[
    ("mobile has no signal", 12),
    ("phone has no signal", 12),
    ("mobile shows no signal", 12),
    ("sim has no signal", 12),
    ("no signal on my mobile", 12),
    ("no network on my mobile", 12),
    ("mobile signal", 8),
    ("no network", 7),
    ("no signal", 3),
    ("sim not working", 7),
    ("sim is not working", 7),
    ("not getting network", 7),
    ("no service on my phone", 8),
];

const MOBILE_DATA_WORDS: &[(&str, u32)] = &[
    ("mobile internet is slow", 12),
    ("mobile data is slow", 12),
    ("slow mobile data", 12),
    ("slow mobile internet", 12),
    ("mobile data", 6),
    ("data is slow", 8),
    ("internet is slow", 5),
    ("slow", 4),
    ("keeps buffering", 4),
];

const OUTAGE_WORDS: &[(&str, u32)] = &[
    ("down", 5),
    ("not working", 5),
    ("isn't working", 5),
    ("is not working", 5),
    ("stopped working", 5),
    ("won't work", 5),
    ("wont work", 5),
    ("no internet", 5),
    ("no connection", 5),
    ("not connecting", 5),
    ("red light", 4),
    ("outage", 5),
    ("dead", 3),
    ("line cut", 5),
    ("keeps dropping", 5),
    ("dropping", 4),
];

const DTH_WORDS: &[(&str, u32)] = &[
    ("dth", 8),
    ("set-top", 8),
    ("set top", 8),
    ("no signal", 7),
    ("dish", 7),
    ("digital tv", 7),
    ("tatasky", 8),
    ("tata sky", 8),
    ("tv is blank", 7),
    ("television", 5),
];

const ADDRESS_WORDS: &[(&str, u32)] = &[
    ("change my address", 10),
    ("change the address", 10),
    ("update my address", 10),
    ("update the address", 10),
    ("address change", 10),
    ("new address", 8),
    ("shift my address", 8),
    ("change of address", 10),
    ("moving to", 4),
];

const PORT_WORDS: &[(&str, u32)] = &[
    ("port my", 9),
    ("port out", 9),
    ("port the number", 9),
    ("port my number", 10),
    ("port to another network", 10),
    ("mobile number portability", 10),
    ("switch network", 7),
    ("another network", 6),
];

const APP_WORDS: &[(&str, u32)] = &[
    ("app is not logging in", 10),
    ("app not logging in", 10),
    ("cannot log in", 8),
    ("can't log in", 8),
    ("unable to log in", 8),
    ("login problem", 9),
    ("login issue", 9),
    ("app login", 9),
    ("reset my password", 8),
    ("sign in", 6),
    ("app is not working", 7),
];

/// `text.contains` matches "down" inside "downgrade". A word feature must be a
/// whole word or phrase, so a downgrade cannot score as an outage.
fn has_word(text: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let mut rest = text;
    while let Some(position) = rest.find(word) {
        let before = rest[..position].chars().next_back();
        let after = rest[position + word.len()..].chars().next();
        let starts_clean = !before.is_some_and(char::is_alphanumeric);
        let ends_clean = !after.is_some_and(char::is_alphanumeric);
        if starts_clean && ends_clean {
            return true;
        }
        let skip = rest[position..].chars().next().map_or(1, char::len_utf8);
        rest = &rest[position + skip..];
    }
    false
}

fn score(text: &str, words: &[(&str, u32)]) -> u32 {
    words
        .iter()
        .filter(|(word, _)| has_word(text, word))
        .map(|(_, weight)| *weight)
        .sum()
}

fn detect_company(request: &str) -> Option<String> {
    let lower = request.to_lowercase();
    let tokens = lower
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect::<Vec<_>>();
    let has_token = |wanted: &str| tokens.contains(&wanted);
    if lower.contains("vodafone idea") || has_token("vodafone") {
        return Some("Vi".into());
    }
    if has_token("airtel") {
        return Some("Airtel".into());
    }
    if has_token("jio") {
        return Some("Jio".into());
    }
    if lower.contains("act fibernet") || has_token("act") {
        return Some("ACT".into());
    }
    if lower.contains("tata play") || lower.contains("tatasky") || lower.contains("tata sky") {
        return Some("Tata Play".into());
    }
    if lower.contains("dish tv") {
        return Some("Dish TV".into());
    }
    if has_token("bsnl") {
        return Some("BSNL".into());
    }
    if has_token("mtnl") {
        return Some("MTNL".into());
    }
    if has_token("vi") {
        return Some("Vi".into());
    }
    None
}

fn prefix(company: &str) -> String {
    company
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|ch| ch.to_ascii_uppercase())
        .take(8)
        .collect::<String>()
}

fn service_for(id: ScenarioId, request: &str) -> Service {
    match id {
        ScenarioId::DthNoSignal => return Service::Dth,
        ScenarioId::MobileNoSignal
        | ScenarioId::MobileDataSlow
        | ScenarioId::MobilePort
        | ScenarioId::AppLogin => return Service::Mobile,
        ScenarioId::BroadbandOutage | ScenarioId::SlowSpeed | ScenarioId::PlanChange => {
            return Service::Broadband
        }
        ScenarioId::GenericSupport => {
            return Service::from_request(request).unwrap_or(Service::Generic)
        }
        ScenarioId::NewConnection => {
            return match Service::from_request(request) {
                Some(Service::Dth) => Service::Dth,
                _ => Service::Broadband,
            }
        }
        _ => {}
    }
    Service::from_request(request).unwrap_or(Service::Broadband)
}

fn technical_department(company: &str, service: Service) -> String {
    match service {
        Service::Broadband => format!("{company} broadband technical"),
        Service::Landline => format!("{company} landline technical"),
        Service::Mobile => format!("{company} mobile technical"),
        Service::Dth => format!("{company} DTH technical"),
        Service::Generic => format!("{company} customer care"),
    }
}

fn base_customer(company: &str, service: Service, status: &str) -> BTreeMap<String, String> {
    let plan = match service {
        Service::Broadband => match company {
            "Airtel" => "Airtel Xstream Fiber 200 Mbps".to_string(),
            "Jio" => "JioFiber 200 Mbps".to_string(),
            "Vi" => "Vi Max Fiber 200 Mbps".to_string(),
            "ACT" => "ACT Fibernet 200 Mbps".to_string(),
            other => format!("{other} broadband 200 Mbps"),
        },
        Service::Mobile => format!("{company} prepaid 2 GB/day"),
        Service::Dth => format!("{company} DTH HD"),
        Service::Landline => format!("{company} landline"),
        Service::Generic => format!("{company} account"),
    };
    BTreeMap::from([
        ("customer_name".into(), CUSTOMER_NAME.into()),
        ("registered_mobile".into(), REGISTERED_MOBILE.into()),
        (
            "registered_mobile_digits".into(),
            REGISTERED_MOBILE_DIGITS.into(),
        ),
        ("plan".into(), plan),
        ("address".into(), "Indiranagar, Bengaluru".into()),
        ("status".into(), status.into()),
        ("service".into(), service.as_str().into()),
        ("company".into(), company.into()),
    ])
}

fn facts(
    company: &str,
    service: Service,
    status: &str,
    pairs: &[(&str, String)],
) -> BTreeMap<String, String> {
    let mut out = base_customer(company, service, status);
    for (key, value) in pairs {
        out.insert((*key).into(), value.clone());
    }
    out
}

/// The caller may know the customer's own facts, never the far end's references.
fn caller_facts(facts: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    const SAFE: &[&str] = &[
        "customer_name",
        "registered_mobile",
        "registered_mobile_digits",
        "plan",
        "address",
        "new_address",
        "status",
        "issue",
        "bill_month",
        "service",
    ];
    facts
        .iter()
        .filter(|(key, _)| SAFE.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

pub fn reference_hash(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in normalize_reference(text).as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

pub fn pair_hash(first: &str, second: &str) -> u64 {
    let text = format!(
        "{}|{}",
        normalize_reference(first),
        normalize_reference(second)
    );
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

fn normalize_reference(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|ch| ch.to_ascii_uppercase())
        .collect()
}

fn check(kind: &str, reference: &str) -> ReferenceCheck {
    ReferenceCheck {
        kind: kind.into(),
        hash: reference_hash(reference),
        pair_hash: None,
    }
}

fn pair_check(kind: &str, primary: &str, secondary: &str) -> ReferenceCheck {
    ReferenceCheck {
        kind: kind.into(),
        hash: reference_hash(primary),
        pair_hash: Some(pair_hash(primary, secondary)),
    }
}

fn tool(name: &str, requires: Vec<ToolGate>, args: &[(&str, String)], say: &[&str]) -> ToolPlan {
    ToolPlan {
        name: name.into(),
        requires,
        args: args
            .iter()
            .map(|(key, value)| ((*key).into(), value.clone()))
            .collect(),
        say: say.iter().map(|word| (*word).into()).collect(),
    }
}

const REFERENCE_FACT_KEYS: &[&str] = &[
    "complaint_id",
    "visit_id",
    "credit_id",
    "cancellation_id",
    "order_id",
    "plan_id",
    "address_id",
    "port_id",
    "bill_id",
    "ticket_id",
    "case_id",
];

#[allow(clippy::too_many_arguments)]
fn role(
    key: &str,
    name: &str,
    department: &str,
    voice: &str,
    human: bool,
    persona: &str,
    task: &str,
    greeting: &str,
    tools: Vec<ToolPlan>,
    mut role_facts: BTreeMap<String, String>,
    reference_tools: &[(&str, &str)],
    transfer_to: Option<&str>,
    wait_s: u32,
) -> RoleBrief {
    let hidden: &[&str] = match key {
        "front-office" => REFERENCE_FACT_KEYS,
        "technical" => &["credit_id"],
        _ => &[],
    };
    for fact in hidden {
        role_facts.remove(*fact);
    }
    RoleBrief {
        key: key.into(),
        name: name.into(),
        department: department.into(),
        voice: voice.into(),
        human,
        persona: persona.into(),
        task: task.into(),
        greeting: greeting.into(),
        tools,
        facts: role_facts,
        reference_tools: reference_tools
            .iter()
            .map(|(fact, tool)| ((*fact).into(), (*tool).into()))
            .collect(),
        transfer_to: transfer_to.map(str::to_string),
        wait_s,
    }
}

fn mobile_tool(name: &str, say: &[&str]) -> ToolPlan {
    tool(name, vec![ToolGate::CallerTurn { min: 1 }], &[], say)
}

fn after(tool: &str) -> ToolGate {
    ToolGate::After { tool: tool.into() }
}

fn caller_says(words: &[&str]) -> ToolGate {
    ToolGate::CallerSays {
        words: words.iter().map(|word| (*word).into()).collect(),
    }
}

fn losing_legs(company: &str, legs: &[(&str, &str, u32)]) -> Vec<LosingLeg> {
    let slug: String = company
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    legs.iter()
        .map(|(leg, department, wait_s)| LosingLeg {
            leg: (*leg).into(),
            department: (*department).into(),
            channel: format!("{slug}:{leg}"),
            wait_s: *wait_s,
        })
        .collect()
}

fn outcome(
    label: &str,
    reference_tool: &str,
    reference_key: &str,
    detail_tool: &str,
    detail_keys: &[&str],
    follow_up: &str,
) -> OutcomePlan {
    OutcomePlan {
        label: label.into(),
        reference_tool: reference_tool.into(),
        reference_key: reference_key.into(),
        detail_tool: Some(detail_tool.into()),
        detail_keys: detail_keys.iter().map(|key| (*key).into()).collect(),
        fallback_ref: "HUMAN HANDOFF".into(),
        follow_up: follow_up.into(),
        additional_references: Vec::new(),
        required_tools: vec![reference_tool.into(), detail_tool.into()],
    }
}

fn caller_brief(
    request: &str,
    company: &str,
    goal: String,
    facts: &BTreeMap<String, String>,
    checks: Vec<ReferenceCheck>,
) -> CallerBrief {
    CallerBrief {
        request: request.into(),
        company: company.into(),
        goal,
        customer_name: CUSTOMER_NAME.into(),
        facts: caller_facts(facts),
        checks,
    }
}

fn menu_step(menu: &str, company: &str, digit: char) -> Option<IvrStep> {
    let label = menu_label(menu, digit)?;
    let (clip, text) = match menu {
        "root" if company == "Airtel" => ("ivr-root", String::new()),
        "root" => ("", root_text(company)),
        "technical" => ("ivr-technical", String::new()),
        "retention" => ("ivr-retention", String::new()),
        "sales" => ("ivr-sales", String::new()),
        "billing" => ("ivr-billing", String::new()),
        "complaint" => ("ivr-complaint", String::new()),
        _ => return None,
    };
    Some(IvrStep {
        menu: menu.into(),
        clip: clip.into(),
        text,
        digit,
        label: label.into(),
    })
}

fn menu_label(menu: &str, digit: char) -> Option<&'static str> {
    Some(match (menu, digit) {
        ("root", '1') => "new connections",
        ("root", '2') => "existing services",
        ("root", '3') => "billing and payments",
        ("root", '4') => "recharge and plans",
        ("root", '5') => "broadband and internet",
        ("root", '6') => "DTH and TV",
        ("root", '7') => "complaint status",
        ("root", '8') => "change of address",
        ("root", '9') => "repeat this menu",
        ("technical", '1') => "mobile services",
        ("technical", '2') => "broadband technical support",
        ("technical", '3') => "DTH and TV",
        ("technical", '4') => "billing and payments",
        ("technical", '5') => "new connection status",
        ("technical", '6') => "complaint status",
        ("technical", '7') => "change of address or plan",
        ("technical", '8') => "service requests",
        ("technical", '9') => "repeat this menu",
        ("retention", '1') => "cancellations",
        ("retention", '2') => "plan changes",
        ("retention", '3') => "billing",
        ("retention", '9') => "repeat this menu",
        ("sales", '1') => "a new broadband connection",
        ("sales", '2') => "new connection status",
        ("sales", '3') => "a new DTH connection",
        ("sales", '9') => "repeat this menu",
        ("billing", '1') => "a billing dispute",
        ("billing", '2') => "payment issues",
        ("billing", '3') => "a duplicate charge",
        ("billing", '9') => "repeat this menu",
        ("complaint", '1') => "complaint status",
        ("complaint", '2') => "escalate a complaint",
        ("complaint", '9') => "repeat this menu",
        _ => return None,
    })
}

fn root_text(company: &str) -> String {
    format!(
        "Thank you for calling {company} customer care. \
         For new connections, press 1. \
         For existing services, press 2. \
         For billing and payments, press 3. \
         For recharge and plans, press 4. \
         For broadband and internet, press 5. \
         For DTH and TV, press 6. \
         For complaint status, press 7. \
         For change of address, press 8. \
         To repeat this menu, press 9."
    )
}

fn default_route(id: ScenarioId, company: &str, service: Service) -> Vec<IvrStep> {
    let steps: &[(&str, char)] = match id {
        ScenarioId::BroadbandOutage | ScenarioId::EngineerVisit => {
            &[("root", '5'), ("technical", '2')]
        }
        ScenarioId::CancelBroadband | ScenarioId::MobilePort => {
            &[("root", '2'), ("retention", '1')]
        }
        ScenarioId::PlanChange => &[("root", '2'), ("retention", '2')],
        ScenarioId::NewConnection => {
            let second = if service == Service::Dth { '3' } else { '1' };
            &[("root", '1'), ("sales", second)]
        }
        ScenarioId::NewConnectionStatus => &[("root", '1'), ("sales", '2')],
        ScenarioId::BillingDispute => &[("root", '3'), ("billing", '1')],
        ScenarioId::DuplicateBill => &[("root", '3'), ("billing", '3')],
        ScenarioId::ComplaintStatus => &[("root", '7'), ("complaint", '1')],
        ScenarioId::DthNoSignal => &[("root", '6')],
        // Mobile service is the technical menu's first branch. Both mobile
        // plans take it; their distinct outcome tools and facts separate them.
        ScenarioId::MobileNoSignal | ScenarioId::MobileDataSlow => {
            &[("root", '5'), ("technical", '1')]
        }
        ScenarioId::AddressChange => &[("root", '8')],
        ScenarioId::AppLogin => &[("root", '5'), ("technical", '8')],
        // A speed complaint is a service request, not a fault repair. It takes
        // its own IVR branch so the call cannot be the outage plan by accident.
        ScenarioId::SlowSpeed => &[("root", '5'), ("technical", '8')],
        ScenarioId::GenericSupport => &[("root", '2')],
    };
    steps
        .iter()
        .filter_map(|(menu, digit)| menu_step(menu, company, *digit))
        .collect()
}

/// The model's route is accepted only when it walks the same menus the plan
/// chose and presses the same sub-menu. The intent is the model's decision; the
/// route for that intent is validated here so a 4B cannot send a new-connection
/// request to the "new connection status" sub-menu.
fn validated_route(
    id: ScenarioId,
    company: &str,
    service: Service,
    draft: &[DraftRouteStep],
) -> Vec<IvrStep> {
    let default = default_route(id, company, service);
    if draft.is_empty() || draft.len() != default.len() {
        return default;
    }
    for (step, fallback) in draft.iter().zip(default.iter()) {
        if step.menu.trim().to_lowercase() != fallback.menu {
            return default;
        }
        if step.digit.trim() != fallback.digit.to_string() {
            return default;
        }
    }
    default
}

fn barge(detail: &str) -> BargePlan {
    BargePlan {
        care_line: "Before I finish, can you confirm the registered mobile number with me?".into(),
        caller_line: format!("Wait, before you complete that, can you confirm the {detail}?"),
        caller_line_early: "Wait, before you complete that, can you confirm the next step?".into(),
    }
}

fn build_plan(
    id: ScenarioId,
    company: &str,
    service: Service,
    request: &str,
    draft_route: &[DraftRouteStep],
    reason: Option<&str>,
    confidence: Option<f32>,
) -> CallPlan {
    let prefix = prefix(company);
    let route = validated_route(id, company, service, draft_route);
    let digits = route.iter().map(|step| step.digit).collect::<String>();
    let status = match id {
        ScenarioId::NewConnection => "no active connection",
        ScenarioId::NewConnectionStatus => "order in progress",
        _ => "active",
    };

    let (caller, legs, outcome, losing) = match id {
        ScenarioId::BroadbandOutage => {
            let complaint = format!("{prefix}-4821");
            let visit_id = "VISIT-4821".to_string();
            let credit = "CR-3DAY-4821".to_string();
            let credit_requested = wants_credit(request);
            let lower = request.to_lowercase();
            let issue = if lower.contains("three days") || lower.contains("red light") {
                "broadband down for three days, router red light".to_string()
            } else {
                request.to_string()
            };
            let mut customer_facts = vec![
                ("issue", issue.clone()),
                ("complaint_id", complaint.clone()),
                ("visit_id", visit_id.clone()),
                ("visit_date", "29 November 2026".into()),
                ("visit_window", "10:00-12:00".into()),
                ("line_result", "fault".into()),
                ("diagnosis", "line cut or ONT fault".into()),
            ];
            if credit_requested {
                customer_facts.push(("credit_id", credit.clone()));
                customer_facts.push(("credit_days", "3".into()));
            }
            let facts = facts(company, service, status, &customer_facts);
            let front_dept = format!("{company} front office");
            let tech_dept = format!("{company} broadband technical");
            let billing_dept = format!("{company} billing and retention");
            let front = role(
                "front-office",
                "Neha",
                &front_dept,
                "neha",
                false,
                "a front-office assistant",
                "Greet the caller, hear the broadband issue, then transfer the call to broadband technical. Do not promise a fix or a credit.",
                &format!("Hello, this is Neha from {company} front office. I'm an AI assistant. How can I help you today?"),
                vec![tool(
                    "transfer",
                    vec![ToolGate::CallerTurn { min: 1 }],
                    &[
                        ("department", tech_dept.clone()),
                        ("reason", "the caller reported a broadband fault".into()),
                    ],
                    &["transfer", "hold", "put you through"],
                )],
                facts.clone(),
                &[],
                Some(tech_dept.as_str()),
                0,
            );
            let tech_task = if credit_requested {
                "The caller's broadband is down. Use the registered mobile in the known facts for the account lookup and the line test even if the caller does not repeat it. Run the line test, offer an engineer visit, and after the caller agrees create the complaint and book the visit. After the visit is booked, if the caller has asked for a credit at any point, say you are transferring to billing and call transfer. Do not repeat the complaint ID instead of transferring."
            } else {
                "The caller's broadband or wifi is not working. Use the registered mobile in the known facts for the account lookup and the line test even if the caller does not repeat it. Run the line test, offer an engineer visit, and after the caller agrees create the complaint and book the visit. Then give the exact complaint ID and the visit details. Do not promise a credit or transfer the call."
            };
            let mut tech_tools = vec![
                mobile_tool("lookup_account", &["check", "look", "account"]),
                tool(
                    "run_line_test",
                    vec![ToolGate::CallerTurn { min: 1 }],
                    &[],
                    &["test", "check", "line"],
                ),
                tool(
                    "create_complaint",
                    vec![ToolGate::CallerTurn { min: 1 }],
                    &[("issue", issue.clone())],
                    &["complaint", "raise", "register", "book"],
                ),
                tool(
                    "book_visit",
                    vec![ToolGate::CallerTurn { min: 1 }],
                    &[
                        ("date", "29 November 2026".into()),
                        ("window", "10:00-12:00".into()),
                    ],
                    &["visit", "engineer", "book"],
                ),
            ];
            if credit_requested {
                tech_tools.push(tool(
                    "transfer",
                    vec![
                        after("book_visit"),
                        ToolGate::Spoken {
                            fact: "complaint_id".into(),
                        },
                        caller_says(&["credit", "billing", "refund", "compensation", "thanks"]),
                    ],
                    &[
                        ("department", billing_dept.clone()),
                        ("reason", "the caller asked for the three-day credit".into()),
                    ],
                    &["transfer", "hold", "billing", "put you through"],
                ));
            }
            let technical = role(
                "technical",
                "Priya",
                &tech_dept,
                "priya",
                false,
                "a broadband technical support agent",
                tech_task,
                &format!("Hello, this is Priya from {company} broadband technical. I'm an AI assistant. Can I have the registered mobile number, and has the router been restarted?"),
                tech_tools,
                facts.clone(),
                &[("complaint_id", "create_complaint"), ("visit_id", "book_visit")],
                if credit_requested {
                    Some(billing_dept.as_str())
                } else {
                    None
                },
                30,
            );
            let mut legs = vec![front, technical];
            let mut outcome = outcome(
                "COMPLAINT",
                "create_complaint",
                "complaint_id",
                "book_visit",
                &["date", "window"],
                "30 Nov, 11 am",
            );
            let mut checks = vec![check("complaint", &complaint)];
            let goal = if credit_requested {
                legs.push(role(
                    "billing",
                    "Suresh",
                    &billing_dept,
                    "suresh",
                    true,
                    "a human billing and retention agent",
                    "The caller wants a three-day credit for the outage. Wait for the caller to ask, then issue the credit and give the exact reference and amount. Do not promise anything that the tool did not return.",
                    &format!("Hi, this is Suresh from {company} billing and retention."),
                    vec![tool(
                        "issue_credit",
                        vec![ToolGate::CallerTurn { min: 1 }],
                        &[("days", "3".into())],
                        &["credit", "issue", "approve", "refund"],
                    )],
                    facts.clone(),
                    &[("credit_id", "issue_credit")],
                    None,
                    90,
                ));
                outcome.additional_references = vec![OutcomeReference {
                    label: "credit".into(),
                    tool: "issue_credit".into(),
                    key: "credit_id".into(),
                }];
                outcome.required_tools = vec![
                    "create_complaint".into(),
                    "book_visit".into(),
                    "issue_credit".into(),
                ];
                checks.push(pair_check("credit", &complaint, &credit));
                "get the fault fixed, an engineer visit booked, the complaint ID, and the three-day credit reference."
            } else {
                outcome.required_tools = vec!["create_complaint".into(), "book_visit".into()];
                "get the fault fixed, an engineer visit booked, and the complaint ID."
            };
            let caller = caller_brief(request, company, goal.into(), &facts, checks);
            (
                caller,
                legs,
                outcome,
                losing_legs(
                    company,
                    &[
                        ("retention", "Retention", 180),
                        ("care", "General care", 900),
                    ],
                ),
            )
        }
        ScenarioId::DthNoSignal => {
            let complaint = format!("{prefix}-6221");
            let visit_id = "VISIT-6221".to_string();
            let facts = facts(
                company,
                Service::Dth,
                status,
                &[
                    (
                        "issue",
                        "DTH set-top box shows no signal, TV is blank".into(),
                    ),
                    ("complaint_id", complaint.clone()),
                    ("visit_id", visit_id.clone()),
                    ("visit_date", "30 November 2026".into()),
                    ("visit_window", "16:00-18:00".into()),
                    ("line_result", "no signal".into()),
                    ("diagnosis", "dish alignment or LNB fault".into()),
                ],
            );
            let dept = format!("{company} DTH support");
            let dth = role(
                "dth-support",
                "Priya",
                &dept,
                "priya",
                false,
                "a DTH technical support agent",
                "The caller's DTH set-top box has no signal. Ask for the registered mobile, confirm the address, create the complaint after the caller agrees, book the engineer visit, and give the exact complaint ID, visit reference, date, and window.",
                &format!("Hello, this is Priya from {company} DTH support. I'm an AI assistant. Can I have the registered mobile number?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "create_complaint",
                        vec![ToolGate::CallerTurn { min: 1 }],
                        &[("issue", "DTH set-top box shows no signal".into())],
                        &["complaint", "raise", "register", "book"],
                    ),
                    tool(
                        "book_visit",
                        vec![ToolGate::CallerTurn { min: 1 }],
                        &[
                            ("date", "30 November 2026".into()),
                            ("window", "16:00-18:00".into()),
                        ],
                        &["visit", "engineer", "book"],
                    ),
                ],
                facts.clone(),
                &[("complaint_id", "create_complaint"), ("visit_id", "book_visit")],
                None,
                0,
            );
            let mut outcome = outcome(
                "COMPLAINT",
                "create_complaint",
                "complaint_id",
                "book_visit",
                &["date", "window"],
                "Engineer will call before arriving",
            );
            outcome.required_tools = vec!["create_complaint".into(), "book_visit".into()];
            let caller = caller_brief(
                request,
                company,
                "get the DTH signal restored, an engineer visit booked, and the complaint ID."
                    .into(),
                &facts,
                vec![check("complaint", &complaint)],
            );
            (
                caller,
                vec![dth],
                outcome,
                losing_legs(
                    company,
                    &[("care", "General care", 600), ("store", "Store", 300)],
                ),
            )
        }
        ScenarioId::MobileNoSignal => {
            let fix_id = format!("{prefix}-NET-6221");
            let signal_result = "no service on the mobile network".to_string();
            let fix =
                "refreshed the network registration and re-seated the SIM profile".to_string();
            let facts = facts(
                company,
                Service::Mobile,
                status,
                &[
                    ("issue", "the mobile shows no signal".into()),
                    ("signal_result", signal_result.clone()),
                    ("levels", "0 bars".into()),
                    (
                        "diagnosis",
                        "the SIM is not registered on the local network".into(),
                    ),
                    ("fix", fix.clone()),
                    ("fix_id", fix_id.clone()),
                    ("recheck", "Signal rechecked in 15 minutes".into()),
                ],
            );
            let dept = format!("{company} mobile network support");
            let mobile = role(
                "mobile-network",
                "Priya",
                &dept,
                "priya",
                false,
                "a mobile network support agent",
                "The caller's mobile has no signal. Use the registered mobile in the known facts for the account lookup and the network check even if the caller does not repeat it. Run the network check, tell the caller the signal result and the diagnosis, offer the network refresh, apply it after the caller agrees, and give the exact fix reference. Stay on the mobile network: do not describe home equipment or another service.",
                &format!("Hello, this is Priya from {company} mobile network support. I'm an AI assistant. Can I have the registered mobile number?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "check_network_status",
                        vec![ToolGate::CallerTurn { min: 1 }],
                        &[],
                        &["network", "signal", "check"],
                    ),
                    tool(
                        "refresh_network_profile",
                        vec![after("check_network_status"), ToolGate::Agreement],
                        &[("fix", fix.clone())],
                        &["refresh", "fix", "apply", "proceed"],
                    ),
                ],
                facts.clone(),
                &[("fix_id", "refresh_network_profile")],
                None,
                0,
            );
            let mut outcome = outcome(
                "NETWORK FIX",
                "refresh_network_profile",
                "fix_id",
                "refresh_network_profile",
                &["signal_result", "fix"],
                "Signal rechecked in 15 minutes",
            );
            outcome.required_tools = vec!["refresh_network_profile".into()];
            let caller = caller_brief(
                request,
                company,
                "get the mobile signal restored, the network check result, and the fix reference."
                    .into(),
                &facts,
                vec![check("network", &fix_id)],
            );
            (
                caller,
                vec![mobile],
                outcome,
                losing_legs(
                    company,
                    &[("care", "General care", 600), ("store", "Store", 300)],
                ),
            )
        }
        ScenarioId::MobileDataSlow => {
            let fix_id = format!("{prefix}-DATA-5140");
            let data_speed_result = "11 Mbps on 4G".to_string();
            let fix = "moved the data session to 4G+ and refreshed the data profile".to_string();
            let facts = facts(
                company,
                Service::Mobile,
                status,
                &[
                    ("issue", "the mobile data is slow".into()),
                    ("data_speed_result", data_speed_result.clone()),
                    ("plan_data", "2 GB/day".into()),
                    (
                        "diagnosis",
                        "the data session stayed on 3G after a network change".into(),
                    ),
                    ("fix", fix.clone()),
                    ("fix_id", fix_id.clone()),
                    ("recheck", "Data speed rechecked in 24 hours".into()),
                ],
            );
            let dept = format!("{company} mobile data support");
            let mobile = role(
                "mobile-data",
                "Priya",
                &dept,
                "priya",
                false,
                "a mobile data support agent",
                "The caller says the mobile data is slow. Use the registered mobile in the known facts for the account lookup and the data speed test even if the caller does not repeat it. Run the data speed test, tell the caller the measured data speed and the diagnosis, offer the data fix, apply it after the caller agrees, and give the exact fix reference. Stay on the mobile data service: do not describe home equipment or another service.",
                &format!("Hello, this is Priya from {company} mobile data support. I'm an AI assistant. Can I have the registered mobile number?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "run_data_speed_test",
                        vec![ToolGate::CallerTurn { min: 1 }],
                        &[],
                        &["data", "speed", "test", "check"],
                    ),
                    tool(
                        "apply_data_fix",
                        vec![after("run_data_speed_test"), ToolGate::Agreement],
                        &[("fix", fix.clone())],
                        &["fix", "apply", "change", "proceed"],
                    ),
                ],
                facts.clone(),
                &[("fix_id", "apply_data_fix")],
                None,
                0,
            );
            let mut outcome = outcome(
                "DATA FIX",
                "apply_data_fix",
                "fix_id",
                "apply_data_fix",
                &["data_speed_result", "fix"],
                "Data speed rechecked in 24 hours",
            );
            outcome.required_tools = vec!["apply_data_fix".into()];
            let caller = caller_brief(
                request,
                company,
                "get the slow mobile data diagnosed, the data speed result, the fix applied, and the fix reference.".into(),
                &facts,
                vec![check("data", &fix_id)],
            );
            (
                caller,
                vec![mobile],
                outcome,
                losing_legs(
                    company,
                    &[("care", "General care", 600), ("store", "Store", 300)],
                ),
            )
        }
        ScenarioId::CancelBroadband => {
            let cancellation = "CANCEL-7788".to_string();
            let lower = request.to_lowercase();
            let reason = if [
                "moving out",
                "moving to",
                "relocating",
                "new home",
                "new flat",
            ]
            .iter()
            .any(|phrase| lower.contains(phrase))
            {
                "the customer is moving out"
            } else {
                "the customer asked to cancel the service"
            };
            let facts = facts(
                company,
                service,
                status,
                &[
                    (
                        "issue",
                        format!("cancel the {} service: {reason}", service.as_str()),
                    ),
                    ("cancellation_id", cancellation.clone()),
                    ("final_bill_date", "15 December 2026".into()),
                    ("cancellation_fee", "nil".into()),
                ],
            );
            let dept = format!("{company} retention");
            let retention = role(
                "retention",
                "Suresh",
                &dept,
                "suresh",
                true,
                "a human retention specialist",
                "The caller wants to cancel the service. Verify the account, confirm the cancellation, cancel the service, and give the cancellation reference and final bill date.",
                &format!("Hi, this is Suresh from {company} retention."),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "cancel_service",
                        vec![ToolGate::Agreement],
                        &[("reason", reason.into())],
                        &["cancel", "disconnect", "close", "proceed"],
                    ),
                ],
                facts.clone(),
                &[("cancellation_id", "cancel_service")],
                None,
                0,
            );
            let outcome = outcome(
                "CANCELLATION",
                "cancel_service",
                "cancellation_id",
                "cancel_service",
                &["final_bill_date"],
                "Final bill emailed",
            );
            let caller = caller_brief(
                request,
                company,
                format!("cancel the {} service and get the cancellation reference and the final bill date.", service.as_str()),
                &facts,
                vec![check("cancellation", &cancellation)],
            );
            (
                caller,
                vec![retention],
                outcome,
                losing_legs(
                    company,
                    &[
                        ("self-serve", "Self-serve", 120),
                        ("care", "General care", 600),
                    ],
                ),
            )
        }
        ScenarioId::NewConnection => {
            let order = "ORDER-5521".to_string();
            let service = if service == Service::Dth {
                Service::Dth
            } else {
                Service::Broadband
            };
            let offered = match service {
                Service::Dth => format!("{company} DTH HD"),
                _ => format!("{company} broadband 300 Mbps"),
            };
            let mut facts = facts(
                company,
                service,
                status,
                &[
                    (
                        "issue",
                        format!("new {} connection at a new flat", service.as_str()),
                    ),
                    ("order_id", order.clone()),
                    ("install_date", "2 December 2026".into()),
                    ("install_window", "10:00-12:00".into()),
                    ("offered_plan", offered.clone()),
                ],
            );
            // A new connection has no current plan. The plan the role knows is
            // the one it is offering, so the model cannot offer the old speed.
            facts.insert("plan".into(), offered.clone());
            let dept = format!("{company} new connections");
            let sales = role(
                "sales",
                "Neha",
                &dept,
                "neha",
                false,
                "a new-connections sales assistant",
                &format!("The caller wants a new {}. Verify the address, offer the {offered} plan, confirm the installation window, create the order, and give the order ID and installation date.", service.as_str()),
                &format!("Hello, this is Neha from {company} new connections. I'm an AI assistant. Can I have the registered mobile number?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "create_order",
                        vec![ToolGate::Agreement],
                        &[("plan", offered.clone())],
                        &["order", "book", "install", "connect", "proceed"],
                    ),
                ],
                facts.clone(),
                &[("order_id", "create_order")],
                None,
                0,
            );
            let outcome = outcome(
                "ORDER",
                "create_order",
                "order_id",
                "create_order",
                &["install_date", "install_window"],
                "Installation confirmed by SMS",
            );
            let caller = caller_brief(
                request,
                company,
                format!("order a new {company} {} connection and get the order ID and installation date.", service.as_str()),
                &facts,
                vec![check("order", &order)],
            );
            (
                caller,
                vec![sales],
                outcome,
                losing_legs(
                    company,
                    &[("self-serve", "Web", 90), ("store", "Store", 300)],
                ),
            )
        }
        ScenarioId::NewConnectionStatus => {
            let order = "ORDER-5521".to_string();
            let facts = facts(
                company,
                service,
                status,
                &[
                    ("issue", "status of an existing new-connection order".into()),
                    ("order_id", order.clone()),
                    ("order_status", "installation scheduled".into()),
                    ("install_date", "2 December 2026".into()),
                ],
            );
            let dept = format!("{company} new connections");
            let desk = role(
                "order-desk",
                "Neha",
                &dept,
                "neha",
                false,
                "a new-connections order-desk assistant",
                "The caller wants the status of an existing new-connection order. Look up the account, check the order status, and give the exact order ID, status, and installation date. Do not create a new order.",
                &format!("Hello, this is Neha from {company} new connections. I'm an AI assistant. Can I have the registered mobile number?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "check_order_status",
                        vec![caller_says(&["status", "order", "installation"])],
                        &[],
                        &["check", "status", "order"],
                    ),
                ],
                facts.clone(),
                &[("order_id", "check_order_status")],
                None,
                0,
            );
            let outcome = outcome(
                "ORDER STATUS",
                "check_order_status",
                "order_id",
                "check_order_status",
                &["status", "install_date"],
                "Installation is scheduled",
            );
            let caller = caller_brief(
                request,
                company,
                "get the status of the new connection order and the installation date.".into(),
                &facts,
                vec![check("order", &order)],
            );
            (
                caller,
                vec![desk],
                outcome,
                losing_legs(
                    company,
                    &[("self-serve", "Web", 90), ("care", "General care", 300)],
                ),
            )
        }
        ScenarioId::PlanChange => {
            let downgrade = is_downgrade_request(request);
            let plan_id = if downgrade {
                "CHANGE-6643".to_string()
            } else {
                "CHANGE-6642".to_string()
            };
            let new_plan = if downgrade {
                format!("{company} broadband 100 Mbps")
            } else {
                format!("{company} broadband 300 Mbps")
            };
            let (issue, direction, task) = if downgrade {
                (
                    "downgrade the broadband plan to a cheaper plan",
                    "cheaper plan",
                    format!("The caller wants a cheaper plan on the existing connection at the same address. Verify the account, offer the {new_plan} plan, confirm it, change the plan, and give the exact plan change reference, the new plan, and the effective date. Do not create a new connection or an order."),
                )
            } else {
                (
                    "upgrade the broadband plan to a higher speed",
                    "higher-speed plan",
                    format!("The caller wants a faster plan on the existing connection at the same address. Verify the account, offer the {new_plan} plan, confirm it, change the plan, and give the exact plan change reference, the new plan, and the effective date. Do not create a new connection or an order."),
                )
            };
            let facts = facts(
                company,
                service,
                status,
                &[
                    ("issue", issue.into()),
                    ("plan_id", plan_id.clone()),
                    ("new_plan", new_plan.clone()),
                    ("effective_date", "3 December 2026".into()),
                ],
            );
            let dept = format!("{company} plan changes");
            let retention = role(
                "plan-changes",
                "Suresh",
                &dept,
                "suresh",
                true,
                "a human plan-change specialist",
                &task,
                &format!("Hi, this is Suresh from {company} plan changes. Can I have the registered mobile number?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "change_plan",
                        vec![ToolGate::Agreement],
                        &[("plan", new_plan.clone())],
                        &["change", "upgrade", "downgrade", "plan", "proceed"],
                    ),
                ],
                facts.clone(),
                &[("plan_id", "change_plan")],
                None,
                0,
            );
            let outcome = outcome(
                "PLAN CHANGE",
                "change_plan",
                "plan_id",
                "change_plan",
                &["new_plan", "effective_date"],
                "New plan active from 3 December 2026",
            );
            let caller = caller_brief(
                request,
                company,
                format!("move to the {direction} and get the plan change reference and the effective date."),
                &facts,
                vec![check("plan", &plan_id)],
            );
            (
                caller,
                vec![retention],
                outcome,
                losing_legs(
                    company,
                    &[("self-serve", "App", 120), ("care", "General care", 600)],
                ),
            )
        }
        ScenarioId::BillingDispute => {
            let credit = "CREDIT-9911".to_string();
            let facts = facts(
                company,
                service,
                status,
                &[
                    ("issue", "a disputed extra charge on the bill".into()),
                    ("credit_id", credit.clone()),
                    ("credit_amount", "450 rupees".into()),
                    ("bill_month", "November 2026".into()),
                ],
            );
            let dept = format!("{company} billing");
            let billing = role(
                "billing-dispute",
                "Suresh",
                &dept,
                "suresh",
                true,
                "a human billing specialist",
                "The caller disputes an extra charge on the bill. Verify the account, confirm the amount, issue the credit, and give the credit reference and amount.",
                &format!("Hi, this is Suresh from {company} billing."),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "issue_credit",
                        vec![caller_says(&["dispute", "extra", "charge", "credit", "refund"])],
                        &[("amount", "450".into()), ("month", "November 2026".into())],
                        &["credit", "dispute", "approve", "refund"],
                    ),
                ],
                facts.clone(),
                &[("credit_id", "issue_credit")],
                None,
                0,
            );
            let outcome = outcome(
                "CREDIT",
                "issue_credit",
                "credit_id",
                "issue_credit",
                &["credit_amount"],
                "Credit on the next bill",
            );
            let caller = caller_brief(
                request,
                company,
                "dispute the extra charge and get the credit reference and the amount.".into(),
                &facts,
                vec![check("credit", &credit)],
            );
            (
                caller,
                vec![billing],
                outcome,
                losing_legs(
                    company,
                    &[
                        ("self-serve", "Self-serve", 120),
                        ("care", "General care", 600),
                    ],
                ),
            )
        }
        ScenarioId::DuplicateBill => {
            let bill = "BILL-8820".to_string();
            let facts = facts(
                company,
                service,
                status,
                &[
                    ("issue", "a duplicate copy of the October bill".into()),
                    ("bill_id", bill.clone()),
                    ("bill_month", "October 2026".into()),
                    ("sent_to", REGISTERED_MOBILE.into()),
                ],
            );
            let dept = format!("{company} billing");
            let billing = role(
                "billing-copy",
                "Suresh",
                &dept,
                "suresh",
                true,
                "a human billing specialist",
                "The caller wants a duplicate copy of the October bill. Verify the account, send the duplicate bill to the registered mobile, and give the bill reference and the destination.",
                &format!("Hi, this is Suresh from {company} billing."),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "send_duplicate_bill",
                        vec![caller_says(&["duplicate", "copy", "bill"])],
                        &[("month", "October 2026".into())],
                        &["duplicate", "copy", "send", "bill"],
                    ),
                ],
                facts.clone(),
                &[("bill_id", "send_duplicate_bill")],
                None,
                0,
            );
            let outcome = outcome(
                "BILL COPY",
                "send_duplicate_bill",
                "bill_id",
                "send_duplicate_bill",
                &["bill_month", "sent_to"],
                "Bill sent to the registered mobile",
            );
            let caller = caller_brief(
                request,
                company,
                "get a duplicate copy of the October bill and the bill reference.".into(),
                &facts,
                vec![check("bill", &bill)],
            );
            (
                caller,
                vec![billing],
                outcome,
                losing_legs(
                    company,
                    &[("self-serve", "App", 90), ("care", "General care", 600)],
                ),
            )
        }
        ScenarioId::ComplaintStatus => {
            let complaint = "CMP-3391".to_string();
            let facts = facts(
                company,
                service,
                status,
                &[
                    ("issue", "status of an existing broadband complaint".into()),
                    ("complaint_id", complaint.clone()),
                    ("complaint_status", "resolved".into()),
                    ("resolved_on", "27 November 2026".into()),
                ],
            );
            let dept = format!("{company} complaint desk");
            let desk = role(
                "complaint-desk",
                "Priya",
                &dept,
                "priya",
                false,
                "a complaint-desk assistant",
                "The caller wants the status of an existing complaint. Look up the account, check the complaint, and give the status and reference. Do not promise a new fix.",
                &format!("Hello, this is Priya from the {company} complaint desk. I'm an AI assistant. Can I have the registered mobile number?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "check_complaint",
                        vec![ToolGate::CallerTurn { min: 1 }],
                        &[],
                        &["check", "status", "complaint"],
                    ),
                ],
                facts.clone(),
                &[("complaint_id", "check_complaint")],
                None,
                0,
            );
            let outcome = outcome(
                "STATUS",
                "check_complaint",
                "complaint_id",
                "check_complaint",
                &["status", "resolved_on"],
                "No further action",
            );
            let caller = caller_brief(
                request,
                company,
                "get the status and reference of the existing complaint.".into(),
                &facts,
                vec![check("complaint", &complaint)],
            );
            (
                caller,
                vec![desk],
                outcome,
                losing_legs(
                    company,
                    &[("self-serve", "App", 60), ("care", "General care", 300)],
                ),
            )
        }
        ScenarioId::EngineerVisit => {
            let visit_id = "VISIT-2210".to_string();
            let issue = match service {
                Service::Landline => "landline fault, engineer visit requested".to_string(),
                Service::Mobile => "mobile fault, engineer visit requested".to_string(),
                Service::Dth => "DTH fault, engineer visit requested".to_string(),
                _ => "slow broadband, engineer visit requested".to_string(),
            };
            let facts = facts(
                company,
                service,
                status,
                &[
                    ("issue", issue),
                    ("visit_id", visit_id.clone()),
                    ("visit_date", "30 November 2026".into()),
                    ("visit_window", "14:00-16:00".into()),
                    ("line_result", "degraded".into()),
                    (
                        "diagnosis",
                        "intermittent signal, engineer check needed".into(),
                    ),
                ],
            );
            let dept = technical_department(company, service);
            let technical = role(
                "technical-visit",
                "Priya",
                &dept,
                "priya",
                false,
                "a technical support agent",
                "The caller wants an engineer visit for a fault or a slow line. Ask for the registered mobile, run a line test, offer the visit window, book the visit after the caller agrees, and give the visit reference and window.",
                &format!("Hello, this is Priya from {dept}. I'm an AI assistant. Can I have the registered mobile number?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "run_line_test",
                        vec![ToolGate::CallerTurn { min: 1 }],
                        &[],
                        &["test", "check", "line", "speed"],
                    ),
                    tool(
                        "book_visit",
                        vec![ToolGate::Agreement],
                        &[
                            ("date", "30 November 2026".into()),
                            ("window", "14:00-16:00".into()),
                        ],
                        &["visit", "engineer", "book"],
                    ),
                ],
                facts.clone(),
                &[("visit_id", "book_visit")],
                None,
                0,
            );
            let outcome = outcome(
                "VISIT",
                "book_visit",
                "visit_id",
                "book_visit",
                &["date", "window"],
                "Engineer will call before arriving",
            );
            let caller = caller_brief(
                request,
                company,
                "book an engineer visit and get the visit reference and the visit window.".into(),
                &facts,
                vec![check("visit", &visit_id)],
            );
            (
                caller,
                vec![technical],
                outcome,
                losing_legs(
                    company,
                    &[("care", "General care", 600), ("store", "Store", 300)],
                ),
            )
        }
        ScenarioId::AddressChange => {
            let address_id = "ADDR-3310".to_string();
            let facts = facts(
                company,
                service,
                status,
                &[
                    ("issue", "change the address on the account".into()),
                    ("new_address", "Whitefield, Bengaluru".into()),
                    ("address_id", address_id.clone()),
                    ("effective_date", "2 December 2026".into()),
                ],
            );
            let dept = format!("{company} account changes");
            let desk = role(
                "account-changes",
                "Neha",
                &dept,
                "neha",
                false,
                "an account-changes assistant",
                "The caller wants to change the address on the account. Look up the account, confirm the new address, update it after the caller agrees, and give the address reference and effective date.",
                &format!("Hello, this is Neha from {company} account changes. I'm an AI assistant. Can I have the registered mobile number?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "update_address",
                        vec![ToolGate::Agreement],
                        &[("address", "Whitefield, Bengaluru".into())],
                        &["address", "update", "change", "confirm"],
                    ),
                ],
                facts.clone(),
                &[("address_id", "update_address")],
                None,
                0,
            );
            let outcome = outcome(
                "ADDRESS",
                "update_address",
                "address_id",
                "update_address",
                &["effective_date"],
                "Address update confirmed by SMS",
            );
            let caller = caller_brief(
                request,
                company,
                "get the address updated to Whitefield and the effective date.".into(),
                &facts,
                vec![check("address", &address_id)],
            );
            (
                caller,
                vec![desk],
                outcome,
                losing_legs(
                    company,
                    &[("self-serve", "App", 120), ("care", "General care", 600)],
                ),
            )
        }
        ScenarioId::MobilePort => {
            let port_id = "PORT-4471".to_string();
            let facts = facts(
                company,
                Service::Mobile,
                status,
                &[
                    ("issue", "port the mobile number to another network".into()),
                    ("port_id", port_id.clone()),
                    ("port_date", "5 December 2026".into()),
                ],
            );
            let dept = format!("{company} retention");
            let retention = role(
                "retention",
                "Suresh",
                &dept,
                "suresh",
                true,
                "a human retention specialist",
                "The caller wants to port the mobile number to another network. Verify the account, confirm the port request, and give the porting reference and porting date. Do not cancel the line.",
                &format!("Hi, this is Suresh from {company} retention."),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "request_port",
                        vec![ToolGate::Agreement],
                        &[],
                        &["port", "request", "transfer", "proceed"],
                    ),
                ],
                facts.clone(),
                &[("port_id", "request_port")],
                None,
                0,
            );
            let outcome = outcome(
                "PORT",
                "request_port",
                "port_id",
                "request_port",
                &["port_date"],
                "Porting SMS within 24 hours",
            );
            let caller = caller_brief(
                request,
                company,
                "port the mobile number to another network and get the porting reference and date."
                    .into(),
                &facts,
                vec![check("port", &port_id)],
            );
            (
                caller,
                vec![retention],
                outcome,
                losing_legs(
                    company,
                    &[("self-serve", "App", 120), ("care", "General care", 600)],
                ),
            )
        }
        ScenarioId::AppLogin => {
            let ticket = "APP-7712".to_string();
            let facts = facts(
                company,
                Service::Mobile,
                status,
                &[
                    ("issue", "the app is not logging in".into()),
                    ("ticket_id", ticket.clone()),
                    ("app_status", "access reset".into()),
                ],
            );
            let dept = format!("{company} digital support");
            let desk = role(
                "digital-support",
                "Priya",
                &dept,
                "priya",
                false,
                "a digital support assistant",
                "The caller cannot log in to the app. Look up the account, reset app access, and give the support reference and the reset status.",
                &format!("Hello, this is Priya from {company} digital support. I'm an AI assistant. Can I have the registered mobile number?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "reset_app_access",
                        vec![caller_says(&["app", "login", "log in", "access"])],
                        &[],
                        &["reset", "access", "app", "login"],
                    ),
                ],
                facts.clone(),
                &[("ticket_id", "reset_app_access")],
                None,
                0,
            );
            let outcome = outcome(
                "APP ACCESS",
                "reset_app_access",
                "ticket_id",
                "reset_app_access",
                &["status"],
                "Reset link sent to the registered mobile",
            );
            let caller = caller_brief(
                request,
                company,
                "get the app login fixed and the support reference.".into(),
                &facts,
                vec![check("app", &ticket)],
            );
            (
                caller,
                vec![desk],
                outcome,
                losing_legs(
                    company,
                    &[("self-serve", "Web", 60), ("care", "General care", 300)],
                ),
            )
        }
        ScenarioId::SlowSpeed => {
            let fix_id = "SPEED-5140".to_string();
            let fix = "moved the router to the 5 GHz band and changed the channel".to_string();
            let facts = facts(
                company,
                service,
                status,
                &[
                    ("issue", "the wifi is slow".into()),
                    ("plan_speed", "200 Mbps".into()),
                    ("speed_result", "42 Mbps on the 2.4 GHz band".into()),
                    (
                        "diagnosis",
                        "Wi-Fi channel congestion on the 2.4 GHz band".into(),
                    ),
                    ("fix_id", fix_id.clone()),
                    ("fix", fix.clone()),
                    ("recheck", "The speed will be rechecked in 24 hours".into()),
                ],
            );
            let dept = format!("{company} broadband speed support");
            let technical = role(
                "speed-support",
                "Priya",
                &dept,
                "priya",
                false,
                "a broadband speed specialist",
                "The caller says the wifi is slow. Use the registered mobile in the known facts for the account lookup and the speed test even if the caller does not repeat it. Run the speed test, tell the caller the measured speed and the diagnosis, offer the channel fix, apply it after the caller agrees, and give the exact fix reference. Do not create a complaint, book a visit, raise a credit, or cancel anything unless the caller asks.",
                &format!("Hello, this is Priya from {company} broadband speed support. I'm an AI assistant. Can I have the registered mobile number, and are you testing over wifi?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "run_speed_test",
                        vec![ToolGate::CallerTurn { min: 1 }],
                        &[],
                        &["speed", "test", "check", "slow"],
                    ),
                    tool(
                        "apply_speed_fix",
                        vec![after("run_speed_test"), ToolGate::Agreement],
                        &[("fix", fix.clone())],
                        &["fix", "apply", "change", "optimise", "optimize", "proceed"],
                    ),
                ],
                facts.clone(),
                &[("fix_id", "apply_speed_fix")],
                None,
                0,
            );
            let outcome = outcome(
                "SPEED FIX",
                "apply_speed_fix",
                "fix_id",
                "apply_speed_fix",
                &["speed_result", "fix"],
                "Speed rechecked in 24 hours",
            );
            let caller = caller_brief(
                request,
                company,
                "get the slow wifi diagnosed, the speed test result, the speed fix applied, and the fix reference.".into(),
                &facts,
                vec![check("fix", &fix_id)],
            );
            (
                caller,
                vec![technical],
                outcome,
                losing_legs(
                    company,
                    &[("self-serve", "App", 120), ("care", "General care", 600)],
                ),
            )
        }
        ScenarioId::GenericSupport => {
            let case = "CASE-9000".to_string();
            let facts = facts(
                company,
                service,
                status,
                &[
                    ("issue", request.to_string()),
                    ("case_id", case.clone()),
                    (
                        "case_next_step",
                        "A specialist will call back within 24 hours".into(),
                    ),
                ],
            );
            let dept = format!("{company} customer care");
            let care = role(
                "customer-care",
                "Neha",
                &dept,
                "neha",
                false,
                "a customer-care assistant",
                "The request did not map to a named service. Ask which service and what outcome the caller needs. When the caller explains, open a case for the specialist queue, then give the exact case reference, the open status, and the next step. Do not invent a reference or promise a fix.",
                &format!("Hello, this is Neha from {company} customer care. I'm an AI assistant. Which service is this about, and what would you like us to do?"),
                vec![
                    mobile_tool("lookup_account", &["check", "look", "account"]),
                    tool(
                        "open_case",
                        vec![ToolGate::CallerTurn { min: 1 }],
                        &[("issue", request.to_string())],
                        &["case", "open", "register", "escalate", "specialist"],
                    ),
                ],
                facts.clone(),
                &[("case_id", "open_case")],
                None,
                0,
            );
            let outcome = outcome(
                "CASE",
                "open_case",
                "case_id",
                "open_case",
                &["status"],
                "A specialist will call back within 24 hours",
            );
            let caller = caller_brief(
                request,
                company,
                "get the request routed and get a case reference and the next step.".into(),
                &facts,
                vec![check("case", &case)],
            );
            (
                caller,
                vec![care],
                outcome,
                losing_legs(
                    company,
                    &[
                        ("self-serve", "Self-serve", 120),
                        ("care", "General care", 600),
                    ],
                ),
            )
        }
    };

    let assessment = if id == ScenarioId::GenericSupport {
        let extra = reason
            .map(|reason| format!(" The reader said: {reason}."))
            .unwrap_or_default();
        format!(
            "The request did not name a supported service or outcome, so the generic care plan opens a case for a specialist, gives the case reference and the callback next step, and closes. It does not apply the broadband outage plan.{extra}"
        )
    } else {
        let confidence = confidence
            .map(|value| format!(" Confidence {:.2}.", value.clamp(0.0, 1.0)))
            .unwrap_or_default();
        let extra = reason
            .map(|reason| format!(" The reader said: {reason}."))
            .unwrap_or_default();
        format!(
            "System 1 read the request as {} for {company} {}; route {digits} goes to {}.{confidence}{extra}",
            id.label(),
            service.as_str(),
            legs.last()
                .map(|leg| leg.department.as_str())
                .unwrap_or("customer care"),
        )
    };

    CallPlan {
        id,
        company: company.into(),
        request: request.into(),
        assessment,
        caller,
        route,
        losing_legs: losing,
        legs,
        outcome,
        barge: Some(barge(&outcome_detail_label(&id))),
    }
}

fn outcome_detail_label(id: &ScenarioId) -> String {
    match id {
        ScenarioId::BillingDispute => "credit amount".into(),
        ScenarioId::PlanChange => "new plan".into(),
        ScenarioId::DuplicateBill => "bill month".into(),
        ScenarioId::AddressChange => "effective date".into(),
        ScenarioId::MobilePort => "porting date".into(),
        ScenarioId::ComplaintStatus => "resolution date".into(),
        ScenarioId::NewConnectionStatus => "installation date".into(),
        ScenarioId::AppLogin => "reset status".into(),
        ScenarioId::CancelBroadband => "final bill date".into(),
        ScenarioId::SlowSpeed => "speed result".into(),
        ScenarioId::MobileNoSignal => "signal result".into(),
        ScenarioId::MobileDataSlow => "data speed result".into(),
        ScenarioId::GenericSupport => "next step".into(),
        _ => "visit window".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(request: &str) -> ScenarioId {
        route(request).id
    }

    #[test]
    fn each_request_selects_its_scenario() {
        assert_eq!(
            ids("My Airtel broadband has been down for three days and the router shows a red light."),
            ScenarioId::BroadbandOutage
        );
        assert_eq!(
            ids("Please cancel my wifi, I'm moving out."),
            ScenarioId::CancelBroadband
        );
        assert_eq!(
            ids("I want a new broadband connection at my new flat."),
            ScenarioId::NewConnection
        );
        assert_eq!(
            ids("There is an extra charge on my bill and I want a refund."),
            ScenarioId::BillingDispute
        );
        assert_eq!(
            ids("What is the status of my complaint from last week?"),
            ScenarioId::ComplaintStatus
        );
        assert_eq!(
            ids("My wifi is slow, please book an engineer."),
            ScenarioId::EngineerVisit
        );
    }

    #[test]
    fn the_three_named_requests_get_three_distinct_plans() {
        let cancel = route("Cancel my subscription from airtel");
        let fault = route("My wifi isn't working please help");
        let slow = route("My wifi is slow please fix");
        assert_eq!(cancel.id, ScenarioId::CancelBroadband);
        assert_eq!(fault.id, ScenarioId::BroadbandOutage);
        assert_eq!(slow.id, ScenarioId::SlowSpeed);
        let ids = [cancel.id, fault.id, slow.id];
        assert_eq!(
            ids.iter()
                .map(|id| id.as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            3
        );
        let digits = |plan: &CallPlan| {
            plan.route
                .iter()
                .map(|step| step.digit.to_string())
                .collect::<String>()
        };
        assert_eq!(digits(&cancel), "21");
        assert_eq!(digits(&fault), "52");
        assert_eq!(digits(&slow), "58");
        assert_ne!(cancel.outcome.label, fault.outcome.label);
        assert_ne!(fault.outcome.label, slow.outcome.label);
        assert_ne!(cancel.legs[0].department, fault.legs[0].department);
        assert_ne!(fault.legs[0].department, slow.legs[0].department);
        assert_ne!(cancel.legs[0].greeting, fault.legs[0].greeting);
        assert_ne!(fault.legs[0].greeting, slow.legs[0].greeting);
        let tools = |plan: &CallPlan| {
            plan.legs
                .iter()
                .flat_map(|leg| leg.tools.iter().map(|tool| tool.name.clone()))
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_ne!(tools(&cancel), tools(&fault));
        assert_ne!(tools(&fault), tools(&slow));
    }

    #[test]
    fn a_new_connection_offers_the_new_plan_not_the_old_speed() {
        let plan = route("I want a new Airtel broadband connection at my new flat.");
        assert_eq!(plan.id, ScenarioId::NewConnection);
        assert_eq!(plan.legs[0].facts["plan"], "Airtel broadband 300 Mbps");
        assert_eq!(plan.caller.facts["plan"], "Airtel broadband 300 Mbps");
    }

    #[test]
    fn a_service_only_request_does_not_become_the_outage_plan() {
        for request in [
            "I need help with my broadband account",
            "My broadband is working fine, I just want to know my plan.",
        ] {
            let plan = route(request);
            assert_eq!(plan.id, ScenarioId::GenericSupport, "{request}");
            assert_eq!(plan.outcome.label, "CASE", "{request}");
        }
    }

    #[test]
    fn a_bill_that_is_higher_than_the_plan_is_a_billing_dispute() {
        for request in [
            "My broadband bill is higher than the plan I bought",
            "Can you explain my broadband charges?",
        ] {
            let plan = route(request);
            assert_eq!(plan.id, ScenarioId::BillingDispute, "{request}");
            assert_eq!(plan.outcome.label, "CREDIT", "{request}");
        }
    }

    #[test]
    fn a_downgrade_is_a_plan_change_to_a_cheaper_plan() {
        for request in [
            "I want to downgrade my plan to a cheaper one.",
            "I want to move to a cheaper plan.",
        ] {
            let plan = route(request);
            assert_eq!(plan.id, ScenarioId::PlanChange, "{request}");
            assert!(
                plan.legs[0].facts["new_plan"].contains("100 Mbps"),
                "{request}: {:?}",
                plan.legs[0].facts
            );
        }
    }

    #[test]
    fn the_word_down_inside_downgrade_is_not_an_outage() {
        assert!(!has_word("I want to downgrade my plan", "down"));
        assert!(has_word("my broadband is down", "down"));
        assert!(has_word("my wifi isn't working", "isn't working"));
        assert!(!has_word("my wifi isn't working", "not working"));
    }

    #[test]
    fn a_slow_request_that_books_an_engineer_is_still_a_visit() {
        let draft = PlanDraft {
            intent: "slow_speed".into(),
            confidence: 0.9,
            ..PlanDraft::default()
        };
        let plan = plan_from_draft(
            "My Airtel broadband is working but slow. Please book an engineer.",
            &draft,
        );
        assert_eq!(plan.id, ScenarioId::EngineerVisit);
    }

    #[test]
    fn a_slow_wifi_request_is_a_speed_test_and_a_speed_fix() {
        let plan = route("My wifi is slow please fix");
        assert_eq!(plan.id, ScenarioId::SlowSpeed);
        assert_eq!(plan.outcome.label, "SPEED FIX");
        assert_eq!(plan.outcome.reference_key, "fix_id");
        assert!(plan
            .legs
            .iter()
            .any(|leg| leg.tools.iter().any(|tool| tool.name == "run_speed_test")));
        assert!(plan
            .legs
            .iter()
            .any(|leg| leg.tools.iter().any(|tool| tool.name == "apply_speed_fix")));
        assert!(!plan
            .legs
            .iter()
            .any(|leg| leg.tools.iter().any(|tool| tool.name == "create_complaint")));
    }

    #[test]
    fn a_wifi_fault_is_a_complaint_and_a_visit_without_an_unasked_credit() {
        let plan = route("My wifi isn't working please help");
        assert_eq!(plan.id, ScenarioId::BroadbandOutage);
        assert_eq!(plan.outcome.label, "COMPLAINT");
        assert!(plan.outcome.additional_references.is_empty());
        assert_eq!(
            plan.outcome.required_tools,
            vec!["create_complaint".to_string(), "book_visit".to_string()]
        );
        assert_eq!(plan.legs.len(), 2);
        assert_eq!(plan.legs[1].wait_s, 30);
        assert!(!plan
            .legs
            .iter()
            .any(|leg| leg.tools.iter().any(|tool| tool.name == "issue_credit")));
    }

    #[test]
    fn a_landline_repair_gets_a_landline_department() {
        let plan = route("My BSNL landline is dead and I need it repaired.");
        assert_eq!(plan.id, ScenarioId::EngineerVisit);
        assert_eq!(plan.company, "BSNL");
        assert_eq!(plan.legs[0].department, "BSNL landline technical");
        assert_eq!(plan.legs[0].facts["service"], "landline");
    }

    #[test]
    fn a_lazy_generic_draft_does_not_hide_a_supported_plan() {
        let draft = PlanDraft {
            intent: "generic_support".into(),
            confidence: 0.3,
            ..PlanDraft::default()
        };
        for (request, expected) in [
            (
                "Cancel my subscription from airtel",
                ScenarioId::CancelBroadband,
            ),
            (
                "My wifi isn't working please help",
                ScenarioId::BroadbandOutage,
            ),
            ("My wifi is slow please fix", ScenarioId::SlowSpeed),
            (
                "I want to downgrade my plan to a cheaper one.",
                ScenarioId::PlanChange,
            ),
        ] {
            assert_eq!(plan_from_draft(request, &draft).id, expected, "{request}");
        }
        assert_eq!(
            plan_from_draft("something unusual happened", &draft).id,
            ScenarioId::GenericSupport
        );
    }

    #[test]
    fn a_generic_plan_does_not_inherit_a_service_the_request_does_not_name() {
        let draft = PlanDraft {
            intent: "generic_support".into(),
            service: "broadband".into(),
            confidence: 0.6,
            ..PlanDraft::default()
        };
        let plan = plan_from_draft("My corporate VPN keeps disconnecting.", &draft);
        assert_eq!(plan.id, ScenarioId::GenericSupport);
        assert_eq!(plan.legs[0].facts["service"], "account");
        assert!(
            !plan.legs[0].facts["plan"].contains("Mbps"),
            "{:?}",
            plan.legs[0].facts
        );
    }

    #[test]
    fn a_cancellation_does_not_invent_a_move() {
        let plan = route("Cancel my subscription from airtel");
        assert_eq!(plan.id, ScenarioId::CancelBroadband);
        assert!(
            !plan.legs[0].facts["issue"].contains("moving out"),
            "{:?}",
            plan.legs[0].facts
        );
    }

    #[test]
    fn an_unseen_request_gets_the_generic_plan_not_broadband() {
        let plan = route("something unusual happened");
        assert_eq!(plan.id, ScenarioId::GenericSupport);
        assert!(
            plan.assessment.contains("did not name a supported service"),
            "{}",
            plan.assessment
        );
        assert!(!plan.route.is_empty());
        assert!(!plan.legs.is_empty());
    }

    #[test]
    fn a_disconnecting_internet_request_is_not_a_cancellation() {
        let plan = route("My corporate VPN keeps disconnecting every ten minutes.");
        assert_ne!(
            plan.id,
            ScenarioId::CancelBroadband,
            "a disconnecting service must not silently cancel the account"
        );
        assert_eq!(plan.id, ScenarioId::GenericSupport);
        assert_eq!(plan.outcome.label, "CASE");
        assert_eq!(plan.outcome.reference_key, "case_id");
        assert!(
            plan.legs
                .iter()
                .any(|leg| leg.tools.iter().any(|tool| tool.name == "open_case")),
            "the generic plan has no terminal tool"
        );
    }

    #[test]
    fn an_upgrade_is_a_plan_change_even_when_the_draft_says_new_connection() {
        for intent in ["new_connection", "broadband_outage", "generic_support"] {
            let draft = PlanDraft {
                intent: intent.into(),
                company: "Airtel".into(),
                service: "broadband".into(),
                confidence: 0.85,
                reason: "upgrade to higher speed plan".into(),
                unclear: false,
                route: vec![],
            };
            let plan = plan_from_draft(
                "I want to upgrade my broadband plan to a higher speed.",
                &draft,
            );
            assert_eq!(plan.id, ScenarioId::PlanChange, "{intent}");
        }
        let draft = PlanDraft {
            intent: "new_connection".into(),
            company: "Airtel".into(),
            service: "broadband".into(),
            confidence: 0.85,
            reason: "upgrade to higher speed plan".into(),
            unclear: false,
            route: vec![],
        };
        let plan = plan_from_draft(
            "I want to upgrade my broadband plan to a higher speed.",
            &draft,
        );
        assert_eq!(plan.outcome.label, "PLAN CHANGE");
        assert_eq!(plan.outcome.reference_key, "plan_id");
        assert_eq!(
            plan.route.iter().map(|step| step.digit).collect::<String>(),
            "22"
        );
        assert_eq!(plan.legs[0].department, "Airtel plan changes");
    }

    #[test]
    fn the_intent_schema_keeps_the_request_supported_plan() {
        for (request, intent, expected) in [
            (
                "I want to upgrade my broadband plan to a higher speed.",
                "new_connection",
                ScenarioId::PlanChange,
            ),
            (
                "My DTH set-top box shows no signal and the TV is blank.",
                "dth_no_signal",
                ScenarioId::DthNoSignal,
            ),
            (
                "I need to change my address on the account.",
                "address_change",
                ScenarioId::AddressChange,
            ),
            (
                "My Jio broadband is down and I need a credit.",
                "broadband_outage",
                ScenarioId::BroadbandOutage,
            ),
            (
                "My corporate VPN keeps disconnecting every ten minutes.",
                "generic_support",
                ScenarioId::GenericSupport,
            ),
        ] {
            let draft = PlanDraft {
                intent: intent.into(),
                company: String::new(),
                service: "broadband".into(),
                confidence: 0.8,
                unclear: false,
                ..PlanDraft::default()
            };
            let plan = plan_from_draft(request, &draft);
            assert_eq!(plan.id, expected, "{request}");
            assert_eq!(
                plan.company,
                if request.contains("Jio") {
                    "Jio"
                } else {
                    "Airtel"
                }
            );
        }
    }

    #[test]
    fn a_draft_that_hedges_on_a_clear_request_uses_the_request_plan() {
        let draft = PlanDraft {
            intent: "generic_support".into(),
            unclear: true,
            ..PlanDraft::default()
        };
        let plan = plan_from_draft("Please cancel my wifi, I'm moving out.", &draft);
        assert_eq!(plan.id, ScenarioId::CancelBroadband);
    }

    #[test]
    fn dth_address_port_duplicate_app_and_status_requests_get_their_own_plans() {
        assert_eq!(
            ids("My DTH set-top box shows no signal and the TV is blank."),
            ScenarioId::DthNoSignal
        );
        assert_eq!(
            ids("I need to change my address on the account."),
            ScenarioId::AddressChange
        );
        assert_eq!(
            ids("I want to port my mobile number to another network."),
            ScenarioId::MobilePort
        );
        assert_eq!(
            ids("Please send me the duplicate bill for October."),
            ScenarioId::DuplicateBill
        );
        assert_eq!(
            ids("The Airtel app is not logging in."),
            ScenarioId::AppLogin
        );
        assert_eq!(
            ids("What is the status of my new connection order?"),
            ScenarioId::NewConnectionStatus
        );
    }

    #[test]
    fn a_named_company_is_the_plan_company() {
        for (request, company) in [
            ("My Jio broadband is down.", "Jio"),
            ("My Vi wifi is not working.", "Vi"),
            ("My ACT fiber is dead.", "ACT"),
            ("My Tata Play DTH has no signal.", "Tata Play"),
        ] {
            let plan = route(request);
            assert_eq!(plan.company, company, "{request}");
            assert!(
                plan.legs
                    .iter()
                    .all(|leg| leg.department.starts_with(company)),
                "{request}: {:?}",
                plan.legs
                    .iter()
                    .map(|leg| &leg.department)
                    .collect::<Vec<_>>()
            );
            assert!(!plan.assessment.contains("Airtel"), "{request}");
        }
    }

    #[test]
    fn a_jio_request_is_not_answered_as_airtel() {
        let plan = route("My Jio broadband is down and I need a credit.");
        assert_eq!(plan.id, ScenarioId::BroadbandOutage);
        assert_eq!(plan.company, "Jio");
        assert_eq!(
            plan.caller.company, "Jio",
            "the caller brief named the wrong company"
        );
        assert_eq!(plan.legs[1].department, "Jio broadband technical");
        assert_eq!(plan.outcome.label, "COMPLAINT");
        assert!(plan.caller.facts["plan"].starts_with("JioFiber"));
    }

    #[test]
    fn a_draft_uses_the_model_intent_and_company() {
        let draft = PlanDraft {
            company: "Jio".into(),
            service: "broadband".into(),
            intent: "broadband_outage".into(),
            confidence: 0.9,
            reason: "the line is down".into(),
            unclear: false,
            route: vec![
                DraftRouteStep {
                    menu: "root".into(),
                    digit: "5".into(),
                },
                DraftRouteStep {
                    menu: "technical".into(),
                    digit: "2".into(),
                },
            ],
        };
        let plan = plan_from_draft("My Jio broadband is down.", &draft);
        assert_eq!(plan.id, ScenarioId::BroadbandOutage);
        assert_eq!(plan.company, "Jio");
        assert_eq!(plan.route[0].digit, '5');
        assert_eq!(plan.route[1].digit, '2');
    }

    #[test]
    fn an_unclear_draft_names_the_gap_instead_of_guessing() {
        let draft = PlanDraft {
            unclear: true,
            intent: "broadband_outage".into(),
            company: "Airtel".into(),
            reason: "the request names no service".into(),
            ..PlanDraft::default()
        };
        let plan = plan_from_draft("Please fix it.", &draft);
        assert_eq!(plan.id, ScenarioId::GenericSupport);
        assert!(plan.assessment.contains("did not name a supported service"));
        assert!(plan.assessment.contains("no service"));
    }

    #[test]
    fn a_wrong_route_draft_falls_back_to_the_validated_route() {
        let draft = PlanDraft {
            intent: "dth_no_signal".into(),
            route: vec![DraftRouteStep {
                menu: "technical".into(),
                digit: "2".into(),
            }],
            ..PlanDraft::default()
        };
        let plan = plan_from_draft("My DTH has no signal.", &draft);
        assert_eq!(plan.id, ScenarioId::DthNoSignal);
        assert_eq!(plan.route[0].menu, "root");
        assert_eq!(plan.route[0].digit, '6');
    }

    #[test]
    fn a_wrong_submenu_for_the_intent_falls_back() {
        let draft = PlanDraft {
            intent: "new_connection".into(),
            route: vec![
                DraftRouteStep {
                    menu: "root".into(),
                    digit: "1".into(),
                },
                DraftRouteStep {
                    menu: "sales".into(),
                    digit: "2".into(),
                },
            ],
            ..PlanDraft::default()
        };
        let plan = plan_from_draft("I want a new broadband connection.", &draft);
        assert_eq!(plan.id, ScenarioId::NewConnection);
        assert_eq!(plan.route[1].digit, '1');
    }

    #[test]
    fn a_role_does_not_see_a_later_roles_reference() {
        let plan = build_plan(
            ScenarioId::BroadbandOutage,
            "Airtel",
            Service::Broadband,
            "broadband down and I want a credit",
            &[],
            None,
            None,
        );
        let front = plan
            .legs
            .iter()
            .find(|leg| leg.key == "front-office")
            .expect("front-office leg");
        assert!(!front.facts.contains_key("complaint_id"));
        assert!(!front.facts.contains_key("credit_id"));
        let technical = plan
            .legs
            .iter()
            .find(|leg| leg.key == "technical")
            .expect("technical leg");
        assert!(!technical.facts.contains_key("credit_id"));
        assert!(technical.facts.contains_key("complaint_id"));
        let billing = plan
            .legs
            .iter()
            .find(|leg| leg.key == "billing")
            .expect("billing leg");
        assert!(billing.facts.contains_key("complaint_id"));
        assert!(billing.facts.contains_key("credit_id"));
    }

    #[test]
    fn the_caller_brief_carries_no_care_plan_or_expected_status() {
        for id in ScenarioId::ALL {
            let plan = build_plan(
                id,
                "Airtel",
                service_for(id, "broadband"),
                "test",
                &[],
                None,
                None,
            );
            let brief = serde_json::to_string(&plan.caller).expect("serializable");
            for forbidden in [
                "Neha",
                "Priya",
                "Suresh",
                "front office",
                "broadband technical",
                "billing and retention",
                "retention",
                "ivr-",
                "transfer",
                "\"status\":\"open\"",
                "\"status\":\"approved\"",
                "CANCEL-7788",
                "ORDER-5521",
                "CREDIT-9911",
                "VISIT-2210",
                "CMP-3391",
                "ADDR-3310",
                "PORT-4471",
                "BILL-8820",
                "APP-7712",
            ] {
                assert!(
                    !brief.contains(forbidden),
                    "the caller brief for {} contains {forbidden}: {brief}",
                    id.as_str()
                );
            }
        }
    }

    #[test]
    fn every_reference_check_matches_its_plaintext_fact() {
        for id in ScenarioId::ALL {
            let plan = build_plan(
                id,
                "Airtel",
                service_for(id, "broadband"),
                "test",
                &[],
                None,
                None,
            );
            for check in &plan.caller.checks {
                let values = plan
                    .legs
                    .iter()
                    .flat_map(|leg| leg.facts.values())
                    .collect::<Vec<_>>();
                if let Some(pair) = check.pair_hash {
                    let matches = plan.legs.iter().any(|leg| {
                        leg.facts
                            .get("credit_id")
                            .is_some_and(|credit| pair_hash("AIRTEL-4821", credit) == pair)
                    });
                    assert!(matches, "{} pair check has no matching facts", id.as_str());
                } else {
                    assert!(
                        values
                            .iter()
                            .any(|value| reference_hash(value) == check.hash),
                        "{} reference check has no matching fact",
                        id.as_str()
                    );
                }
            }
        }
    }

    #[test]
    fn every_role_tool_is_gated_and_has_an_owner() {
        for id in ScenarioId::ALL {
            let plan = build_plan(
                id,
                "Airtel",
                service_for(id, "broadband"),
                "test",
                &[],
                None,
                None,
            );
            for leg in &plan.legs {
                assert!(!leg.tools.is_empty(), "{} has no tools", leg.key);
                assert_eq!(
                    leg.facts
                        .get("registered_mobile_digits")
                        .map(String::as_str),
                    Some("9812345678")
                );
                for tool in &leg.tools {
                    assert!(!tool.requires.is_empty(), "{} is ungated", tool.name);
                    assert!(!tool.say.is_empty(), "{} has no fallback words", tool.name);
                }
            }
            assert!(!plan.outcome.reference_tool.is_empty());
            assert!(plan.legs.iter().any(|leg| leg
                .tools
                .iter()
                .any(|tool| tool.name == plan.outcome.reference_tool)));
        }
    }

    #[test]
    fn no_outcome_tool_waits_for_the_informational_lookup() {
        for id in ScenarioId::ALL {
            let plan = build_plan(
                id,
                "Airtel",
                service_for(id, "broadband"),
                "test",
                &[],
                None,
                None,
            );
            for leg in &plan.legs {
                for tool in &leg.tools {
                    if tool.name == "lookup_account" {
                        continue;
                    }
                    assert!(
                        !tool.requires.iter().any(|gate| matches!(
                            gate,
                            ToolGate::After { tool } if tool == "lookup_account"
                        )),
                        "{} {} still waits for the informational lookup",
                        id.as_str(),
                        tool.name
                    );
                }
            }
        }
    }

    #[test]
    fn every_required_outcome_tool_is_owned_by_a_role() {
        for id in ScenarioId::ALL {
            let plan = build_plan(
                id,
                "Airtel",
                service_for(id, "broadband"),
                "test",
                &[],
                None,
                None,
            );
            for name in &plan.outcome.required_tools {
                assert!(
                    plan.legs
                        .iter()
                        .any(|leg| leg.tools.iter().any(|tool| tool.name == *name)),
                    "{} requires {} but no role owns it",
                    id.as_str(),
                    name
                );
            }
        }
    }

    #[test]
    fn a_mobile_no_signal_request_gets_a_mobile_network_fix_not_dth_or_wifi() {
        let plan = route("My mobile has no signal.");
        assert_eq!(plan.id, ScenarioId::MobileNoSignal);
        assert_eq!(plan.company, "Airtel");
        assert_eq!(
            plan.route.iter().map(|step| step.digit).collect::<String>(),
            "51"
        );
        assert_eq!(plan.department(), "Airtel mobile network support");
        assert_eq!(plan.outcome.label, "NETWORK FIX");
        assert_eq!(plan.outcome.reference_key, "fix_id");
        let tools = plan
            .legs
            .iter()
            .flat_map(|leg| leg.tools.iter())
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>();
        assert!(tools.contains(&"check_network_status"));
        assert!(tools.contains(&"refresh_network_profile"));
        assert!(!tools.contains(&"create_complaint"));
        assert!(!tools.contains(&"book_visit"));
        assert!(!tools.contains(&"run_speed_test"));
        for (key, value) in &plan.legs[0].facts {
            let lower = value.to_lowercase();
            assert!(
                !lower.contains("dth")
                    && !lower.contains("set-top")
                    && !lower.contains("wifi")
                    && !lower.contains("wi-fi")
                    && !lower.contains("router"),
                "{key} invents home equipment: {value}"
            );
        }
    }

    #[test]
    fn a_mobile_slow_request_gets_a_mobile_data_fix_not_the_wifi_speed_plan() {
        let plan = route("My mobile internet is slow.");
        assert_eq!(plan.id, ScenarioId::MobileDataSlow);
        assert_eq!(plan.company, "Airtel");
        assert_eq!(
            plan.route.iter().map(|step| step.digit).collect::<String>(),
            "51"
        );
        assert_eq!(plan.department(), "Airtel mobile data support");
        assert_eq!(plan.outcome.label, "DATA FIX");
        assert_eq!(plan.outcome.reference_key, "fix_id");
        assert_eq!(plan.legs[0].facts["plan"], "Airtel prepaid 2 GB/day");
        let tools = plan
            .legs
            .iter()
            .flat_map(|leg| leg.tools.iter())
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>();
        assert!(tools.contains(&"run_data_speed_test"));
        assert!(tools.contains(&"apply_data_fix"));
        assert!(!tools.contains(&"run_speed_test"));
        assert!(!tools.contains(&"apply_speed_fix"));
        assert!(!tools.contains(&"create_complaint"));
        assert!(!tools.contains(&"book_visit"));
        for (key, value) in &plan.legs[0].facts {
            let lower = value.to_lowercase();
            assert!(
                !lower.contains("dth")
                    && !lower.contains("set-top")
                    && !lower.contains("wifi")
                    && !lower.contains("wi-fi")
                    && !lower.contains("router")
                    && !lower.contains("2.4 ghz"),
                "{key} invents a broadband fact: {value}"
            );
        }
    }

    #[test]
    fn the_five_named_requests_get_distinct_plans_and_answers() {
        let plans = [
            route("Cancel my subscription from airtel"),
            route("My wifi isn't working please help"),
            route("My wifi is slow please fix"),
            route("My mobile has no signal."),
            route("My mobile internet is slow."),
        ];
        let ids = plans
            .iter()
            .map(|plan| plan.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(ids.len(), 5);
        let labels = plans
            .iter()
            .map(|plan| plan.outcome.label.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(labels.len(), 5, "{labels:?}");
        let departments = plans
            .iter()
            .map(|plan| plan.department().to_string())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(departments.len(), 5, "{departments:?}");
        let greetings = plans
            .iter()
            .map(|plan| plan.legs[0].greeting.clone())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(greetings.len(), 5, "{greetings:?}");
        let tools = plans
            .iter()
            .map(|plan| {
                plan.legs
                    .iter()
                    .flat_map(|leg| leg.tools.iter().map(|tool| tool.name.clone()))
                    .collect::<std::collections::BTreeSet<_>>()
            })
            .collect::<Vec<_>>();
        for (index, first) in tools.iter().enumerate() {
            for second in tools.iter().skip(index + 1) {
                assert_ne!(first, second);
            }
        }
    }

    #[test]
    fn a_mobile_model_draft_cannot_become_dth_or_another_company() {
        let draft = PlanDraft {
            company: "Jio".into(),
            service: "dth".into(),
            intent: "dth_no_signal".into(),
            confidence: 0.95,
            reason: "the model guessed a DTH request".into(),
            unclear: false,
            route: vec![DraftRouteStep {
                menu: "root".into(),
                digit: "6".into(),
            }],
        };
        let plan = plan_from_draft("My mobile has no signal.", &draft);
        assert_eq!(plan.id, ScenarioId::MobileNoSignal);
        assert_eq!(plan.company, "Airtel");
        assert_eq!(plan.legs[0].facts["service"], "mobile");
        assert_eq!(plan.legs[0].department, "Airtel mobile network support");
        assert_eq!(plan.route[0].digit, '5');
        assert_eq!(plan.route[1].digit, '1');
    }

    #[test]
    fn a_mobile_slow_model_draft_cannot_become_the_wifi_speed_plan() {
        let draft = PlanDraft {
            company: "Airtel".into(),
            service: "broadband".into(),
            intent: "slow_speed".into(),
            confidence: 0.95,
            reason: "the model guessed a broadband speed request".into(),
            unclear: false,
            route: vec![],
        };
        let plan = plan_from_draft("My mobile internet is slow.", &draft);
        assert_eq!(plan.id, ScenarioId::MobileDataSlow);
        assert_eq!(plan.legs[0].facts["service"], "mobile");
        assert_eq!(plan.legs[0].department, "Airtel mobile data support");
        assert_eq!(plan.outcome.label, "DATA FIX");
    }

    #[test]
    fn an_unknown_mobile_request_gets_generic_care_not_a_wrong_plan() {
        let plan = route("My mobile is doing something strange.");
        assert_eq!(plan.id, ScenarioId::GenericSupport);
        assert_eq!(plan.legs[0].facts["service"], "mobile");
        assert_eq!(plan.outcome.label, "CASE");
        assert!(!plan
            .legs
            .iter()
            .flat_map(|leg| leg.tools.iter())
            .any(|tool| matches!(
                tool.name.as_str(),
                "create_complaint"
                    | "book_visit"
                    | "cancel_service"
                    | "run_speed_test"
                    | "refresh_network_profile"
            )));
    }

    #[test]
    fn a_mobile_plan_change_is_not_silently_built_as_broadband() {
        let plan = route("I want to upgrade my mobile plan.");
        assert_eq!(plan.id, ScenarioId::GenericSupport);
        assert_eq!(plan.legs[0].facts["service"], "mobile");
        assert_eq!(plan.outcome.label, "CASE");
        assert!(!plan.legs[0].facts["plan"].contains("Mbps"));
    }

    #[test]
    fn a_dth_request_still_gets_the_dth_plan() {
        let plan = route("My DTH set-top box shows no signal and the TV is blank.");
        assert_eq!(plan.id, ScenarioId::DthNoSignal);
        assert_eq!(plan.legs[0].department, "Airtel DTH support");
        assert_eq!(plan.outcome.label, "COMPLAINT");
    }

    #[test]
    fn a_dth_outage_word_does_not_beat_the_dth_service() {
        let plan = route("My DTH is not working.");
        assert_eq!(plan.id, ScenarioId::DthNoSignal);
        assert_eq!(plan.legs[0].department, "Airtel DTH support");
    }

    #[test]
    fn every_required_tool_produces_an_outcome_key() {
        for id in ScenarioId::ALL {
            let plan = build_plan(
                id,
                "Airtel",
                service_for(id, "broadband"),
                "test",
                &[],
                None,
                None,
            );
            for name in &plan.outcome.required_tools {
                let produces_reference = plan.outcome.reference_tool == *name;
                let produces_detail = plan.outcome.detail_tool.as_deref() == Some(name.as_str());
                let produces_extra = plan
                    .outcome
                    .additional_references
                    .iter()
                    .any(|reference| reference.tool == *name);
                assert!(
                    produces_reference || produces_detail || produces_extra,
                    "{} requires {} but that tool has no outcome key",
                    id.as_str(),
                    name
                );
            }
        }
    }

    #[test]
    fn every_plan_has_a_route_a_cast_and_a_barge() {
        for id in ScenarioId::ALL {
            let plan = build_plan(
                id,
                "Airtel",
                service_for(id, "broadband"),
                "test",
                &[],
                None,
                None,
            );
            assert!(!plan.route.is_empty(), "{} has no route", id.as_str());
            assert!(
                plan.route
                    .iter()
                    .all(|step| menu_label(&step.menu, step.digit).is_some()),
                "{} has an invalid route",
                id.as_str()
            );
            assert!(!plan.legs.is_empty(), "{} has no cast", id.as_str());
            let barge = plan.barge.expect("a barge beat");
            assert!(
                !barge.caller_line_early.is_empty(),
                "{} has no early barge beat",
                id.as_str()
            );
            assert!(!barge.caller_line.is_empty(), "{}", id.as_str());
        }
    }

    #[test]
    fn every_transfer_names_a_department_and_a_reason() {
        for id in ScenarioId::ALL {
            let plan = build_plan(
                id,
                "Airtel",
                service_for(id, "broadband"),
                "test",
                &[],
                None,
                None,
            );
            for leg in &plan.legs {
                for tool in leg.tools.iter().filter(|tool| tool.name == "transfer") {
                    assert!(
                        tool.args
                            .get("department")
                            .is_some_and(|value| !value.is_empty()),
                        "{} transfer has no department",
                        leg.key
                    );
                    assert!(
                        tool.args
                            .get("reason")
                            .is_some_and(|value| !value.is_empty()),
                        "{} transfer has no reason",
                        leg.key
                    );
                }
            }
        }
    }

    #[test]
    fn the_hashes_are_stable_and_case_insensitive() {
        assert_eq!(reference_hash("AIRTEL-4821"), reference_hash("airtel 4821"));
        assert_eq!(
            pair_hash("AIRTEL-4821", "CR-3DAY-4821"),
            pair_hash("airtel-4821", "cr 3day 4821")
        );
        assert_eq!(
            pair_hash("AIRTEL-4821", "CR-3DAY-4821"),
            0x3c48_0105_c759_f82e
        );
        assert_ne!(reference_hash("AIRTEL-4821"), reference_hash("AIRTEL-4822"));
    }

    #[test]
    fn the_dth_plan_routes_to_dth_and_has_no_credit_leg() {
        let plan = route("My DTH set-top box shows no signal.");
        assert_eq!(plan.id, ScenarioId::DthNoSignal);
        assert_eq!(plan.route[0].digit, '6');
        assert!(plan.department().contains("DTH"));
        assert_eq!(plan.outcome.label, "COMPLAINT");
        assert!(plan.outcome.additional_references.is_empty());
        assert!(!plan
            .legs
            .iter()
            .flat_map(|leg| leg.tools.iter())
            .any(|tool| tool.name == "issue_credit"));
    }

    #[test]
    fn the_address_plan_routes_to_address_change() {
        let plan = route("I need to change my address on the account.");
        assert_eq!(plan.id, ScenarioId::AddressChange);
        assert_eq!(plan.route[0].digit, '8');
        assert_eq!(plan.department(), "Airtel account changes");
        assert_eq!(plan.outcome.label, "ADDRESS");
        assert!(plan.caller.facts.contains_key("new_address"));
    }

    #[test]
    fn the_port_plan_does_not_cancel_or_create_an_order() {
        let plan = route("I want to port my mobile number to another network.");
        assert_eq!(plan.id, ScenarioId::MobilePort);
        assert_eq!(plan.outcome.reference_tool, "request_port");
        let tools = plan
            .legs
            .iter()
            .flat_map(|leg| leg.tools.iter())
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>();
        assert!(tools.contains(&"request_port"));
        assert!(!tools.contains(&"cancel_service"));
        assert!(!tools.contains(&"create_order"));
    }

    #[test]
    fn a_new_connection_status_does_not_create_an_order() {
        let plan = route("What is the status of my new connection order?");
        assert_eq!(plan.id, ScenarioId::NewConnectionStatus);
        let tools = plan
            .legs
            .iter()
            .flat_map(|leg| leg.tools.iter())
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>();
        assert!(tools.contains(&"check_order_status"));
        assert!(!tools.contains(&"create_order"));
        assert_eq!(plan.outcome.reference_tool, "check_order_status");
    }

    #[test]
    fn the_broadband_plan_requires_the_complaint_visit_and_credit() {
        let plan =
            route("My Airtel broadband has been down for three days and I need a credit note.");
        assert_eq!(
            plan.outcome.required_tools,
            vec![
                "create_complaint".to_string(),
                "book_visit".to_string(),
                "issue_credit".to_string()
            ]
        );
        assert_eq!(plan.outcome.additional_references.len(), 1);
        assert_eq!(plan.outcome.additional_references[0].key, "credit_id");
    }
}
