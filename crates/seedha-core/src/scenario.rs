//! The request-driven call plan.
//!
//! The System 1 router is the fast reflex layer. It reads the customer's
//! request, picks one scenario, and returns a typed plan: the IVR digits, the
//! department, the cast of care roles, their tools and facts, and the desired
//! outcome. The line executes the plan; the two agents only see their own
//! brief. No cloud model is involved.

use std::collections::BTreeMap;

use seedha_line_protocol::{CallerBrief, ReferenceCheck, RoleBrief, ToolGate, ToolPlan};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenarioId {
    BroadbandOutage,
    CancelBroadband,
    NewConnection,
    BillingDispute,
    ComplaintStatus,
    EngineerVisit,
}

impl ScenarioId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BroadbandOutage => "broadband_outage",
            Self::CancelBroadband => "cancel_broadband",
            Self::NewConnection => "new_connection",
            Self::BillingDispute => "billing_dispute",
            Self::ComplaintStatus => "complaint_status",
            Self::EngineerVisit => "engineer_visit",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::BroadbandOutage => "Broadband outage",
            Self::CancelBroadband => "Cancel broadband",
            Self::NewConnection => "New connection",
            Self::BillingDispute => "Billing dispute",
            Self::ComplaintStatus => "Complaint status",
            Self::EngineerVisit => "Engineer visit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IvrStep {
    pub clip: String,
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
pub struct OutcomePlan {
    pub label: String,
    pub reference_tool: String,
    pub reference_key: String,
    pub detail_tool: Option<String>,
    pub detail_keys: Vec<String>,
    pub fallback_ref: String,
    pub follow_up: String,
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
    pub barge_demo: bool,
}

impl CallPlan {
    pub fn department(&self) -> &str {
        self.legs
            .last()
            .map(|leg| leg.department.as_str())
            .unwrap_or("Airtel customer care")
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

const COMPANY: &str = "Airtel";
const CUSTOMER_NAME: &str = "Ravi Kumar";
const REGISTERED_MOBILE: &str = "98123 45678";

/// The System 1 router. Weighted word features, no model call, stable order on
/// ties. Every branch returns a complete plan, so an unseen request falls back
/// to the broadband outage plan instead of an empty call.
pub fn route(request: &str) -> CallPlan {
    let lower = request.to_lowercase();
    let scores = [
        (ScenarioId::CancelBroadband, score(&lower, CANCEL_WORDS)),
        (ScenarioId::NewConnection, score(&lower, NEW_WORDS)),
        (ScenarioId::BillingDispute, score(&lower, BILLING_WORDS)),
        (ScenarioId::ComplaintStatus, score(&lower, STATUS_WORDS)),
        (ScenarioId::EngineerVisit, score(&lower, VISIT_WORDS)),
        (ScenarioId::BroadbandOutage, score(&lower, OUTAGE_WORDS)),
    ];
    let chosen = scores
        .iter()
        .copied()
        .filter(|(_, value)| *value > 0)
        .max_by_key(|(_, value)| *value)
        .map(|(id, _)| id)
        .unwrap_or(ScenarioId::BroadbandOutage);
    build(chosen, request)
}

const CANCEL_WORDS: &[(&str, u32)] = &[
    ("cancel", 6),
    ("disconnect", 6),
    ("terminate", 6),
    ("close my", 5),
    ("stop my", 4),
    ("surrender", 5),
    ("give notice", 5),
    ("moving out", 4),
    ("moving house", 3),
    ("no longer need", 4),
];

const NEW_WORDS: &[(&str, u32)] = &[
    ("new connection", 7),
    ("new broadband", 6),
    ("new wifi", 5),
    ("new internet", 5),
    ("new flat", 5),
    ("new home", 5),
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
    ("dispute", 6),
    ("extra charge", 6),
    ("overcharged", 6),
    ("wrong bill", 6),
    ("charged twice", 6),
    ("duplicate charge", 6),
    ("refund", 4),
    ("bill is wrong", 5),
    ("extra amount", 5),
    ("charged extra", 5),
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
];

const OUTAGE_WORDS: &[(&str, u32)] = &[
    ("down", 5),
    ("not working", 5),
    ("no internet", 5),
    ("red light", 4),
    ("outage", 5),
    ("dead", 3),
    ("line cut", 5),
    ("broadband", 2),
    ("wifi", 2),
];

fn score(text: &str, words: &[(&str, u32)]) -> u32 {
    words
        .iter()
        .filter(|(word, _)| text.contains(word))
        .map(|(_, weight)| *weight)
        .sum()
}

fn build(id: ScenarioId, request: &str) -> CallPlan {
    match id {
        ScenarioId::BroadbandOutage => broadband_outage(request),
        ScenarioId::CancelBroadband => cancel_broadband(request),
        ScenarioId::NewConnection => new_connection(request),
        ScenarioId::BillingDispute => billing_dispute(request),
        ScenarioId::ComplaintStatus => complaint_status(request),
        ScenarioId::EngineerVisit => engineer_visit(request),
    }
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

fn check(kind: &str, reference: &str, status: &str) -> ReferenceCheck {
    ReferenceCheck {
        kind: kind.into(),
        hash: reference_hash(reference),
        pair_hash: None,
        status: status.into(),
    }
}

fn pair_check(kind: &str, primary: &str, secondary: &str, status: &str) -> ReferenceCheck {
    ReferenceCheck {
        kind: kind.into(),
        hash: reference_hash(primary),
        pair_hash: Some(pair_hash(primary, secondary)),
        status: status.into(),
    }
}

fn facts(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    let mut out = base_customer();
    for (key, value) in pairs {
        out.insert((*key).into(), (*value).into());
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
        "status",
        "issue",
        "bill_month",
    ];
    facts
        .iter()
        .filter(|(key, _)| SAFE.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn base_customer() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("customer_name".into(), CUSTOMER_NAME.into()),
        ("registered_mobile".into(), REGISTERED_MOBILE.into()),
        ("registered_mobile_digits".into(), "9812345678".into()),
        ("plan".into(), "Airtel Xstream Fiber 200 Mbps".into()),
        ("address".into(), "Indiranagar, Bengaluru".into()),
        ("status".into(), "active".into()),
    ])
}

fn tool(name: &str, requires: Vec<ToolGate>, args: &[(&str, &str)], say: &[&str]) -> ToolPlan {
    ToolPlan {
        name: name.into(),
        requires,
        args: args
            .iter()
            .map(|(key, value)| ((*key).into(), (*value).into()))
            .collect(),
        say: say.iter().map(|word| (*word).into()).collect(),
    }
}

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
    role_facts: BTreeMap<String, String>,
    reference_tools: &[(&str, &str)],
    transfer_to: Option<&str>,
) -> RoleBrief {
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
        wait_s: 0,
    }
}

fn mobile_tool(name: &str, say: &[&str]) -> ToolPlan {
    tool(name, vec![ToolGate::Mobile], &[], say)
}

fn after(tool: &str) -> ToolGate {
    ToolGate::After { tool: tool.into() }
}

fn caller_says(words: &[&str]) -> ToolGate {
    ToolGate::CallerSays {
        words: words.iter().map(|word| (*word).into()).collect(),
    }
}

fn broadband_outage(request: &str) -> CallPlan {
    let fact_map = facts(&[
        ("issue", "broadband down for three days, router red light"),
        ("complaint_id", "AIRTEL-4821"),
        ("visit_id", "VISIT-4821"),
        ("visit_date", "29 November 2026"),
        ("visit_window", "10:00-12:00"),
        ("credit_id", "CR-3DAY-4821"),
        ("credit_days", "3"),
        ("line_result", "fault"),
        ("diagnosis", "line cut or ONT fault"),
    ]);
    let reference_tools = [
        ("complaint_id", "create_complaint"),
        ("credit_id", "issue_credit"),
    ];
    let front = role(
        "front-office",
        "Neha",
        "Airtel front office",
        "neha",
        false,
        "a front-office assistant",
        "Greet the caller, hear the broadband issue, then transfer the call to broadband technical. Do not promise a fix or a credit.",
        "Hello, this is Neha from Airtel front office. I'm an AI assistant. How can I help you today?",
        vec![tool(
            "transfer",
            vec![ToolGate::CallerTurn { min: 1 }],
            &[
                ("department", "Airtel broadband technical"),
                ("reason", "the caller reported a broadband fault"),
            ],
            &["transfer", "hold", "put you through"],
        )],
        fact_map.clone(),
        &reference_tools,
        Some("Airtel broadband technical"),
    );
    let technical = role(
        "technical",
        "Priya",
        "Airtel broadband technical",
        "priya",
        false,
        "a broadband technical support agent",
        "The caller's broadband is down. Ask for the registered mobile, run a line test, offer an engineer visit, and after the caller agrees create the complaint and book the visit. When the caller asks for the credit, transfer to billing.",
        "Hello, this is Priya from Airtel broadband technical. I'm an AI assistant. Can I have the registered mobile number, and has the router been restarted?",
        vec![
            mobile_tool("lookup_account", &["check", "look", "account"]),
            tool(
                "run_line_test",
                vec![after("lookup_account")],
                &[],
                &["test", "check", "line"],
            ),
            tool(
                "create_complaint",
                vec![after("run_line_test"), ToolGate::Agreement],
                &[("issue", "broadband down for three days")],
                &["complaint", "raise", "register", "book"],
            ),
            tool(
                "book_visit",
                vec![after("create_complaint"), ToolGate::Agreement],
                &[
                    ("date", "29 November 2026"),
                    ("window", "10:00-12:00"),
                ],
                &["visit", "engineer", "book"],
            ),
            tool(
                "transfer",
                vec![
                    after("book_visit"),
                    caller_says(&["credit", "billing", "thanks"]),
                ],
                &[
                    ("department", "Airtel billing and retention"),
                    ("reason", "the caller asked for the three-day credit"),
                ],
                &["transfer", "hold", "billing", "put you through"],
            ),
        ],
        fact_map.clone(),
        &reference_tools,
        Some("Airtel billing and retention"),
    );
    let billing = role(
        "billing",
        "Suresh",
        "Airtel billing and retention",
        "suresh",
        true,
        "a human billing and retention agent",
        "The caller wants a three-day credit for the outage. Wait for the caller to ask, then issue the credit and give the exact reference and amount. Do not promise anything that the tool did not return.",
        "Hi, this is Suresh from Airtel billing and retention.",
        vec![tool(
            "issue_credit",
            vec![caller_says(&["credit", "dispute", "extra", "refund"])],
            &[("days", "3")],
            &["credit", "issue", "approve", "refund"],
        )],
        fact_map.clone(),
        &reference_tools,
        None,
    );

    CallPlan {
        id: ScenarioId::BroadbandOutage,
        company: COMPANY.into(),
        request: request.into(),
        assessment: "The request is a broadband outage. The plan runs the broadband IVR and the front-office, technical, and billing roles.".into(),
        caller: CallerBrief {
            request: request.into(),
            company: COMPANY.into(),
            goal: "get the fault fixed, an engineer visit booked, the complaint ID, and the three-day credit reference.".into(),
            opening: "The customer's Airtel broadband has been down for three days, and the router shows a red light. They restarted it twice. Can you get it fixed?".into(),
            customer_name: CUSTOMER_NAME.into(),
            facts: caller_facts(&fact_map),
            checks: vec![
                check("complaint", "AIRTEL-4821", "open"),
                pair_check("credit", "AIRTEL-4821", "CR-3DAY-4821", "approved"),
            ],
            steps: vec![
                "Say the broadband has been down for three days and the router shows a red light.".into(),
                "Give the registered mobile when asked, and say the router was restarted twice.".into(),
                "Accept an engineer visit when it is offered.".into(),
                "Ask for the complaint ID after the visit is agreed.".into(),
                "Ask for the three-day credit reference after the complaint ID.".into(),
                "Verify both references, thank the agent, and close.".into(),
            ],
        },
        route: vec![
            IvrStep {
                clip: "ivr-root".into(),
                digit: '5',
                label: "broadband and internet".into(),
            },
            IvrStep {
                clip: "ivr-technical".into(),
                digit: '2',
                label: "broadband technical support".into(),
            },
        ],
        losing_legs: vec![
            LosingLeg {
                leg: "retention".into(),
                department: "Retention".into(),
                channel: "airtel:retention".into(),
                wait_s: 180,
            },
            LosingLeg {
                leg: "care".into(),
                department: "General care".into(),
                channel: "airtel:care".into(),
                wait_s: 900,
            },
        ],
        legs: vec![
            front,
            RoleBrief {
                wait_s: 30,
                ..technical
            },
            RoleBrief {
                wait_s: 90,
                ..billing
            },
        ],
        outcome: OutcomePlan {
            label: "COMPLAINT".into(),
            reference_tool: "create_complaint".into(),
            reference_key: "complaint_id".into(),
            detail_tool: Some("book_visit".into()),
            detail_keys: vec!["date".into(), "window".into()],
            fallback_ref: "HUMAN HANDOFF".into(),
            follow_up: "30 Nov, 11 am".into(),
        },
        barge_demo: true,
    }
}

fn cancel_broadband(request: &str) -> CallPlan {
    let fact_map = facts(&[
        (
            "issue",
            "cancel the broadband because the customer is moving out",
        ),
        ("cancellation_id", "CANCEL-7788"),
        ("final_bill_date", "15 December 2026"),
        ("cancellation_fee", "nil"),
    ]);
    let retention = role(
        "retention",
        "Suresh",
        "Airtel retention",
        "suresh",
        true,
        "a human retention specialist",
        "The caller wants to cancel the broadband because they are moving out. Verify the account, confirm the cancellation, cancel the service, and give the cancellation reference and final bill date.",
        "Hi, this is Suresh from Airtel retention.",
        vec![
            mobile_tool("lookup_account", &["check", "look", "account"]),
            tool(
                "cancel_service",
                vec![ToolGate::Agreement],
                &[("reason", "customer is moving out")],
                &["cancel", "disconnect", "close", "proceed"],
            ),
        ],
        fact_map.clone(),
        &[("cancellation_id", "cancel_service")],
        None,
    );

    CallPlan {
        id: ScenarioId::CancelBroadband,
        company: COMPANY.into(),
        request: request.into(),
        assessment: "The request is a cancellation. The plan runs the existing-services IVR into retention, not the broadband technical queue.".into(),
        caller: CallerBrief {
            request: request.into(),
            company: COMPANY.into(),
            goal: "cancel the Airtel Xstream Fiber broadband and get the cancellation reference and the final bill date.".into(),
            opening: "The customer wants to cancel their Airtel wifi because they're moving out. They'd also like the cancellation reference and the final bill date.".into(),
            customer_name: CUSTOMER_NAME.into(),
            facts: caller_facts(&fact_map),
            checks: vec![check("cancellation", "CANCEL-7788", "confirmed")],
            steps: vec![
                "Say the customer is moving out and wants to cancel the broadband.".into(),
                "Give the registered mobile when asked.".into(),
                "Confirm the cancellation when the agent reads it back.".into(),
                "Ask for the cancellation reference and the final bill date.".into(),
                "Verify the reference, thank the agent, and close.".into(),
            ],
        },
        route: vec![
            IvrStep {
                clip: "ivr-root".into(),
                digit: '2',
                label: "existing services".into(),
            },
            IvrStep {
                clip: "ivr-retention".into(),
                digit: '1',
                label: "cancellations".into(),
            },
        ],
        losing_legs: vec![
            LosingLeg {
                leg: "self-serve".into(),
                department: "Self-serve".into(),
                channel: "airtel:app".into(),
                wait_s: 120,
            },
            LosingLeg {
                leg: "care".into(),
                department: "General care".into(),
                channel: "airtel:care".into(),
                wait_s: 600,
            },
        ],
        legs: vec![retention],
        outcome: OutcomePlan {
            label: "CANCELLATION".into(),
            reference_tool: "cancel_service".into(),
            reference_key: "cancellation_id".into(),
            detail_tool: Some("cancel_service".into()),
            detail_keys: vec!["final_bill_date".into()],
            fallback_ref: "HUMAN HANDOFF".into(),
            follow_up: "Final bill emailed".into(),
        },
        barge_demo: false,
    }
}

fn new_connection(request: &str) -> CallPlan {
    let fact_map = facts(&[
        ("issue", "new broadband connection at a new flat"),
        ("order_id", "ORDER-5521"),
        ("install_date", "2 December 2026"),
        ("install_window", "10:00-12:00"),
        ("offered_plan", "Airtel Xstream Fiber 300 Mbps"),
    ]);
    let sales = role(
        "sales",
        "Neha",
        "Airtel new connections",
        "neha",
        false,
        "a new-connections sales assistant",
        "The caller wants a new broadband connection. Verify the address, offer the 300 Mbps plan, confirm the installation window, create the order, and give the order ID and installation date.",
        "Hello, this is Neha from Airtel new connections. I'm an AI assistant. Can I have the registered mobile number?",
        vec![
            mobile_tool("lookup_account", &["check", "look", "account"]),
            tool(
                "create_order",
                vec![ToolGate::Agreement],
                &[("plan", "Airtel Xstream Fiber 300 Mbps")],
                &["order", "book", "install", "connect", "proceed"],
            ),
        ],
        fact_map.clone(),
        &[("order_id", "create_order")],
        None,
    );

    CallPlan {
        id: ScenarioId::NewConnection,
        company: COMPANY.into(),
        request: request.into(),
        assessment: "The request is a new connection. The plan runs the new-connections IVR into sales, not the existing-service queues.".into(),
        caller: CallerBrief {
            request: request.into(),
            company: COMPANY.into(),
            goal: "order a new Airtel Xstream Fiber connection and get the order ID and installation date.".into(),
            opening: "The customer wants a new Airtel broadband connection at their new flat in Indiranagar. What plans are available, and when can it be installed?".into(),
            customer_name: CUSTOMER_NAME.into(),
            facts: caller_facts(&fact_map),
            checks: vec![check("order", "ORDER-5521", "confirmed")],
            steps: vec![
                "Say the customer wants a new broadband connection at a new flat.".into(),
                "Give the registered mobile and address when asked.".into(),
                "Ask about the plan and the installation window.".into(),
                "Accept the installation window when it is offered.".into(),
                "Ask for the order ID and installation date.".into(),
                "Verify the reference, thank the agent, and close.".into(),
            ],
        },
        route: vec![
            IvrStep {
                clip: "ivr-root".into(),
                digit: '1',
                label: "new connections".into(),
            },
            IvrStep {
                clip: "ivr-sales".into(),
                digit: '1',
                label: "new broadband connection".into(),
            },
        ],
        losing_legs: vec![
            LosingLeg {
                leg: "self-serve".into(),
                department: "Web".into(),
                channel: "airtel:web".into(),
                wait_s: 90,
            },
            LosingLeg {
                leg: "store".into(),
                department: "Store".into(),
                channel: "airtel:store".into(),
                wait_s: 300,
            },
        ],
        legs: vec![sales],
        outcome: OutcomePlan {
            label: "ORDER".into(),
            reference_tool: "create_order".into(),
            reference_key: "order_id".into(),
            detail_tool: Some("create_order".into()),
            detail_keys: vec!["install_date".into(), "install_window".into()],
            fallback_ref: "HUMAN HANDOFF".into(),
            follow_up: "Installation confirmed by SMS".into(),
        },
        barge_demo: false,
    }
}

fn billing_dispute(request: &str) -> CallPlan {
    let fact_map = facts(&[
        ("issue", "a disputed extra charge on the bill"),
        ("credit_id", "CREDIT-9911"),
        ("credit_amount", "450 rupees"),
        ("bill_month", "November 2026"),
    ]);
    let billing = role(
        "billing-dispute",
        "Suresh",
        "Airtel billing",
        "suresh",
        true,
        "a human billing specialist",
        "The caller disputes an extra charge on the bill. Verify the account, confirm the amount, issue the credit, and give the credit reference and amount.",
        "Hi, this is Suresh from Airtel billing.",
        vec![
            mobile_tool("lookup_account", &["check", "look", "account"]),
            tool(
                "issue_credit",
                vec![caller_says(&[
                    "dispute",
                    "extra",
                    "charge",
                    "credit",
                    "refund",
                ])],
                &[("amount", "450"), ("month", "November 2026")],
                &["credit", "dispute", "approve", "refund"],
            ),
        ],
        fact_map.clone(),
        &[("credit_id", "issue_credit")],
        None,
    );

    CallPlan {
        id: ScenarioId::BillingDispute,
        company: COMPANY.into(),
        request: request.into(),
        assessment: "The request is a billing dispute. The plan runs the billing IVR into a human billing specialist.".into(),
        caller: CallerBrief {
            request: request.into(),
            company: COMPANY.into(),
            goal: "dispute the extra charge and get the credit reference and the amount.".into(),
            opening: "There's an extra 450 rupees on the customer's Airtel bill this month. They want it disputed and credited.".into(),
            customer_name: CUSTOMER_NAME.into(),
            facts: caller_facts(&fact_map),
            checks: vec![check("credit", "CREDIT-9911", "approved")],
            steps: vec![
                "Say there is an extra 450 rupees on this month's bill.".into(),
                "Give the registered mobile when asked.".into(),
                "Ask for the charge to be disputed and credited.".into(),
                "Ask for the credit reference and the amount.".into(),
                "Verify the reference, thank the agent, and close.".into(),
            ],
        },
        route: vec![
            IvrStep {
                clip: "ivr-root".into(),
                digit: '3',
                label: "billing and payments".into(),
            },
            IvrStep {
                clip: "ivr-billing".into(),
                digit: '1',
                label: "billing dispute".into(),
            },
        ],
        losing_legs: vec![
            LosingLeg {
                leg: "self-serve".into(),
                department: "Self-serve".into(),
                channel: "airtel:app".into(),
                wait_s: 120,
            },
            LosingLeg {
                leg: "care".into(),
                department: "General care".into(),
                channel: "airtel:care".into(),
                wait_s: 600,
            },
        ],
        legs: vec![billing],
        outcome: OutcomePlan {
            label: "CREDIT".into(),
            reference_tool: "issue_credit".into(),
            reference_key: "credit_id".into(),
            detail_tool: Some("issue_credit".into()),
            detail_keys: vec!["credit_amount".into()],
            fallback_ref: "HUMAN HANDOFF".into(),
            follow_up: "Credit on the next bill".into(),
        },
        barge_demo: false,
    }
}

fn complaint_status(request: &str) -> CallPlan {
    let fact_map = facts(&[
        ("issue", "status of an existing broadband complaint"),
        ("complaint_id", "CMP-3391"),
        ("complaint_status", "resolved"),
        ("resolved_on", "27 November 2026"),
    ]);
    let desk = role(
        "complaint-desk",
        "Priya",
        "Airtel complaint desk",
        "priya",
        false,
        "a complaint-desk assistant",
        "The caller wants the status of an existing complaint. Look up the account, check the complaint, and give the status and reference. Do not promise a new fix.",
        "Hello, this is Priya from the Airtel complaint desk. I'm an AI assistant. Can I have the registered mobile number?",
        vec![
            mobile_tool("lookup_account", &["check", "look", "account"]),
            tool(
                "check_complaint",
                vec![ToolGate::CallerTurn { min: 1 }],
                &[],
                &["check", "status", "complaint"],
            ),
        ],
        fact_map.clone(),
        &[("complaint_id", "check_complaint")],
        None,
    );

    CallPlan {
        id: ScenarioId::ComplaintStatus,
        company: COMPANY.into(),
        request: request.into(),
        assessment: "The request is a complaint-status check. The plan runs the complaint-status IVR into the complaint desk.".into(),
        caller: CallerBrief {
            request: request.into(),
            company: COMPANY.into(),
            goal: "get the status and reference of the existing complaint.".into(),
            opening: "The customer raised a complaint last week about their broadband. They'd like to know the status and the reference.".into(),
            customer_name: CUSTOMER_NAME.into(),
            facts: caller_facts(&fact_map),
            checks: vec![check("complaint", "CMP-3391", "resolved")],
            steps: vec![
                "Say the customer raised a complaint last week and wants the status.".into(),
                "Give the registered mobile when asked.".into(),
                "Ask for the complaint reference and the status.".into(),
                "Verify the reference, thank the agent, and close.".into(),
            ],
        },
        route: vec![
            IvrStep {
                clip: "ivr-root".into(),
                digit: '7',
                label: "complaint status".into(),
            },
            IvrStep {
                clip: "ivr-complaint".into(),
                digit: '1',
                label: "check complaint status".into(),
            },
        ],
        losing_legs: vec![
            LosingLeg {
                leg: "self-serve".into(),
                department: "App".into(),
                channel: "airtel:app".into(),
                wait_s: 60,
            },
            LosingLeg {
                leg: "care".into(),
                department: "General care".into(),
                channel: "airtel:care".into(),
                wait_s: 300,
            },
        ],
        legs: vec![desk],
        outcome: OutcomePlan {
            label: "STATUS".into(),
            reference_tool: "check_complaint".into(),
            reference_key: "complaint_id".into(),
            detail_tool: Some("check_complaint".into()),
            detail_keys: vec!["status".into(), "resolved_on".into()],
            fallback_ref: "HUMAN HANDOFF".into(),
            follow_up: "No further action".into(),
        },
        barge_demo: false,
    }
}

fn engineer_visit(request: &str) -> CallPlan {
    let fact_map = facts(&[
        ("issue", "slow broadband, engineer visit requested"),
        ("visit_id", "VISIT-2210"),
        ("visit_date", "30 November 2026"),
        ("visit_window", "14:00-16:00"),
        ("line_result", "degraded"),
        ("diagnosis", "intermittent signal, engineer check needed"),
    ]);
    let technical = role(
        "technical-visit",
        "Priya",
        "Airtel broadband technical",
        "priya",
        false,
        "a broadband technical support agent",
        "The caller wants an engineer visit for a slow line. Ask for the registered mobile, run a line test, offer the visit window, book the visit after the caller agrees, and give the visit reference and window.",
        "Hello, this is Priya from Airtel broadband technical. I'm an AI assistant. Can I have the registered mobile number?",
        vec![
            mobile_tool("lookup_account", &["check", "look", "account"]),
            tool(
                "run_line_test",
                vec![after("lookup_account")],
                &[],
                &["test", "check", "line", "speed"],
            ),
            tool(
                "book_visit",
                vec![ToolGate::Agreement],
                &[("date", "30 November 2026"), ("window", "14:00-16:00")],
                &["visit", "engineer", "book"],
            ),
        ],
        fact_map.clone(),
        &[("visit_id", "book_visit")],
        None,
    );

    CallPlan {
        id: ScenarioId::EngineerVisit,
        company: COMPANY.into(),
        request: request.into(),
        assessment: "The request is an engineer visit. The plan runs the broadband technical IVR into a technical role that books a visit without a billing handoff.".into(),
        caller: CallerBrief {
            request: request.into(),
            company: COMPANY.into(),
            goal: "book an engineer visit and get the visit reference and the visit window.".into(),
            opening: "The customer's Airtel broadband is working but slow. They'd like an engineer to check it.".into(),
            customer_name: CUSTOMER_NAME.into(),
            facts: caller_facts(&fact_map),
            checks: vec![check("visit", "VISIT-2210", "booked")],
            steps: vec![
                "Say the broadband is working but slow and an engineer is needed.".into(),
                "Give the registered mobile when asked.".into(),
                "Accept the engineer visit window when it is offered.".into(),
                "Ask for the visit reference and window.".into(),
                "Verify the reference, thank the agent, and close.".into(),
            ],
        },
        route: vec![
            IvrStep {
                clip: "ivr-root".into(),
                digit: '5',
                label: "broadband and internet".into(),
            },
            IvrStep {
                clip: "ivr-technical".into(),
                digit: '2',
                label: "broadband technical support".into(),
            },
        ],
        losing_legs: vec![
            LosingLeg {
                leg: "care".into(),
                department: "General care".into(),
                channel: "airtel:care".into(),
                wait_s: 600,
            },
            LosingLeg {
                leg: "store".into(),
                department: "Store".into(),
                channel: "airtel:store".into(),
                wait_s: 300,
            },
        ],
        legs: vec![technical],
        outcome: OutcomePlan {
            label: "VISIT".into(),
            reference_tool: "book_visit".into(),
            reference_key: "visit_id".into(),
            detail_tool: Some("book_visit".into()),
            detail_keys: vec!["date".into(), "window".into()],
            fallback_ref: "HUMAN HANDOFF".into(),
            follow_up: "Engineer will call before arriving".into(),
        },
        barge_demo: false,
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
    fn an_unseen_request_falls_back_to_a_complete_plan() {
        let plan = route("something unusual happened");
        assert_eq!(plan.id, ScenarioId::BroadbandOutage);
        assert!(!plan.route.is_empty());
        assert!(!plan.legs.is_empty());
    }

    #[test]
    fn three_requests_take_three_different_routes_and_departments() {
        let cancel = route("cancel my wifi");
        let new = route("new broadband connection");
        let billing = route("billing dispute about an extra charge");
        assert_eq!(
            (cancel.route[0].digit, cancel.route[1].clip.as_str()),
            ('2', "ivr-retention")
        );
        assert_eq!(
            (new.route[0].digit, new.route[1].clip.as_str()),
            ('1', "ivr-sales")
        );
        assert_eq!(
            (billing.route[0].digit, billing.route[1].clip.as_str()),
            ('3', "ivr-billing")
        );
        assert_ne!(cancel.department(), new.department());
        assert_ne!(new.department(), billing.department());
    }

    #[test]
    fn the_caller_brief_carries_no_care_plan() {
        for request in [
            "cancel my wifi",
            "new broadband connection",
            "billing dispute",
            "complaint status",
            "book an engineer",
            "broadband down",
        ] {
            let plan = route(request);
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
                "CANCEL-7788",
                "ORDER-5521",
                "CREDIT-9911",
                "VISIT-2210",
                "CMP-3391",
            ] {
                assert!(
                    !brief.contains(forbidden),
                    "the caller brief for {request} contains {forbidden}: {brief}"
                );
            }
        }
    }

    #[test]
    fn every_reference_check_matches_its_plaintext_fact() {
        for request in [
            "broadband down",
            "cancel my wifi",
            "new broadband connection",
            "billing dispute",
            "complaint status",
            "book an engineer",
        ] {
            let plan = route(request);
            for check in &plan.caller.checks {
                let tools = plan
                    .legs
                    .iter()
                    .flat_map(|leg| leg.tools.iter())
                    .map(|tool| tool.name.as_str())
                    .collect::<Vec<_>>();
                assert!(tools.iter().any(|name| *name != "transfer"), "no tools");
                if let Some(pair) = check.pair_hash {
                    let matches = plan.legs.iter().any(|leg| {
                        leg.facts
                            .get("credit_id")
                            .is_some_and(|credit| pair_hash("AIRTEL-4821", credit) == pair)
                    });
                    assert!(matches, "the pair check has no matching facts");
                } else {
                    let matches = plan.legs.iter().any(|leg| {
                        leg.facts
                            .values()
                            .any(|value| reference_hash(value) == check.hash)
                    });
                    assert!(matches, "the reference check has no matching fact");
                }
            }
        }
    }

    #[test]
    fn every_role_tool_is_gated_and_has_an_owner() {
        for id in [
            ScenarioId::BroadbandOutage,
            ScenarioId::CancelBroadband,
            ScenarioId::NewConnection,
            ScenarioId::BillingDispute,
            ScenarioId::ComplaintStatus,
            ScenarioId::EngineerVisit,
        ] {
            let plan = build(id, "test");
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
    fn every_transfer_names_a_department_and_a_reason() {
        for id in [
            ScenarioId::BroadbandOutage,
            ScenarioId::CancelBroadband,
            ScenarioId::NewConnection,
            ScenarioId::BillingDispute,
            ScenarioId::ComplaintStatus,
            ScenarioId::EngineerVisit,
        ] {
            let plan = build(id, "test");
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
    fn the_retention_role_carries_the_cancellation_reference() {
        let plan = route("cancel my wifi");
        let leg = plan.legs.first().expect("a retention leg");
        assert_eq!(leg.key, "retention");
        assert_eq!(
            leg.reference_tools
                .get("cancellation_id")
                .map(String::as_str),
            Some("cancel_service")
        );
        assert!(leg.tools.iter().any(|tool| tool.name == "cancel_service"));
    }

    #[test]
    fn the_assessment_names_the_request_shape_not_a_script() {
        let cancel = route("cancel my wifi");
        assert!(cancel.assessment.to_lowercase().contains("cancellation"));
        assert!(!cancel.assessment.contains("Suresh"));
    }
}
