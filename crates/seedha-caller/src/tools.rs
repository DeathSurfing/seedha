//! The caller's own deterministic tools. This copy is intentional: the caller
//! and care agents share no crate except `seedha-line-protocol`.

use serde::Serialize;
use serde_json::{json, Value};

pub const CUSTOMER_PHONE: &str = "98123 45678";

// FNV-1a 64 of the normalized references. The production source deliberately
// carries no plaintext care ID; only the hashes of the expected complaint and
// of the expected complaint/credit pair.
const COMPLAINT_HASH: u64 = 0x88b0_836d_1f75_a309;
const PAIR_HASH: u64 = 0x3c48_0105_c759_f82e;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolDefinition {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub function: FunctionDefinition,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FunctionDefinition {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

fn tool(
    name: &'static str,
    description: &'static str,
    properties: Value,
    required: &[&str],
) -> ToolDefinition {
    ToolDefinition {
        kind: "function",
        function: FunctionDefinition {
            name,
            description,
            parameters: json!({
                "type": "object",
                "properties": properties,
                "required": required,
                "additionalProperties": false,
            }),
        },
    }
}

pub fn prober_tools() -> Vec<ToolDefinition> {
    vec![
        tool(
            "lookup_customer",
            "Look up the customer profile by registered mobile number. Call this before your first spoken line.",
            json!({
                "phone": {
                    "type": "string",
                    "description": "Registered mobile number"
                }
            }),
            &["phone"],
        ),
        tool(
            "check_complaint",
            "Check a complaint's status and whether a visit is booked. Supply the complaint ID you heard on the call. The result never includes the visit date, the engineer, or a credit reference.",
            json!({
                "complaint_id": {
                    "type": "string",
                    "description": "Complaint ID you heard on the call"
                }
            }),
            &["complaint_id"],
        ),
        tool(
            "check_credit",
            "Verify a complaint ID and credit reference you have already heard on the call. Supply both. The result is only a validity confirmation.",
            json!({
                "complaint_id": {
                    "type": "string",
                    "description": "Complaint ID you heard on the call"
                },
                "credit_id": {
                    "type": "string",
                    "description": "Credit reference you heard on the call"
                }
            }),
            &["complaint_id", "credit_id"],
        ),
    ]
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DemoTools;

impl DemoTools {
    pub fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        if !args.is_object() {
            return Err(format!("{name}: arguments must be a JSON object"));
        }
        match name {
            "lookup_customer" => {
                require_customer_phone(&args)?;
                Ok(customer())
            }
            "check_complaint" => {
                require_complaint(&args)?;
                Ok(json!({
                    "status": "open",
                    "visit_booked": true,
                }))
            }
            "check_credit" => {
                let complaint_id = require_complaint(&args)?;
                let credit_id = required_str(&args, "credit_id")?;
                if pair_hash(&complaint_id, &credit_id) == PAIR_HASH {
                    Ok(json!({ "valid": true }))
                } else {
                    Err("the credit reference does not match the complaint".into())
                }
            }
            other => Err(format!("unknown tool {other:?}")),
        }
    }
}

fn customer() -> Value {
    json!({
        "name": "Ravi Kumar",
        "phone": CUSTOMER_PHONE,
        "plan": "Airtel Xstream Fiber 200 Mbps",
        "status": "active",
        "address": "Indiranagar, Bengaluru",
    })
}

fn required_str(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("missing or empty required argument {key:?}"))
}

fn require_customer_phone(args: &Value) -> Result<(), String> {
    let phone = required_str(args, "phone")?;
    if normalize_phone(&phone) == normalize_phone(CUSTOMER_PHONE) {
        Ok(())
    } else {
        Err(format!("no customer found for phone {phone:?}"))
    }
}

fn require_complaint(args: &Value) -> Result<String, String> {
    let complaint_id = required_str(args, "complaint_id")?;
    if complaint_hash(&complaint_id) == COMPLAINT_HASH {
        Ok(complaint_id)
    } else {
        Err(format!("no complaint found for id {complaint_id:?}"))
    }
}

fn normalize_reference(input: &str) -> String {
    input
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|ch| ch.to_ascii_uppercase())
        .collect()
}

fn hash_reference(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

fn complaint_hash(complaint_id: &str) -> u64 {
    hash_reference(&normalize_reference(complaint_id))
}

fn pair_hash(complaint_id: &str, credit_id: &str) -> u64 {
    hash_reference(&format!(
        "{}|{}",
        normalize_reference(complaint_id),
        normalize_reference(credit_id)
    ))
}

fn normalize_phone(input: &str) -> String {
    let digits: String = input.chars().filter(char::is_ascii_digit).collect();
    match digits.strip_prefix("91") {
        Some(rest) if rest.len() == 10 => rest.to_string(),
        _ => digits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEMO_COMPLAINT: &str = "AIRTEL-4821";
    const DEMO_CREDIT: &str = "CR-3DAY-4821";

    fn call(name: &str, args: Value) -> Result<Value, String> {
        DemoTools.call(name, args)
    }

    #[test]
    fn the_expected_hashes_match_the_demo_pair() {
        assert_eq!(complaint_hash(DEMO_COMPLAINT), COMPLAINT_HASH);
        assert_eq!(pair_hash(DEMO_COMPLAINT, DEMO_CREDIT), PAIR_HASH);
        assert_eq!(complaint_hash("airtel 4821"), COMPLAINT_HASH);
        assert_ne!(pair_hash(DEMO_COMPLAINT, "CR-3DAY-0000"), PAIR_HASH);
    }

    #[test]
    fn the_profile_has_no_complaint_or_credit() {
        let profile = call("lookup_customer", json!({ "phone": "98123 45678" })).unwrap();
        assert!(profile.get("credit").is_none());
        assert!(profile.get("complaint_id").is_none());
    }

    #[test]
    fn check_complaint_returns_only_status_and_visit_booked() {
        let result = call("check_complaint", json!({ "complaint_id": DEMO_COMPLAINT })).unwrap();
        assert_eq!(result, json!({ "status": "open", "visit_booked": true }));
        assert!(result.get("visit").is_none());
        assert!(result.get("credit").is_none());
        assert!(result.get("credit_id").is_none());
        assert!(result.get("engineer").is_none());
    }

    #[test]
    fn check_complaint_rejects_a_complaint_id_the_caller_did_not_hear() {
        let error = call("check_complaint", json!({ "complaint_id": "AIRTEL-0000" })).unwrap_err();
        assert!(!error.contains(DEMO_COMPLAINT));
    }

    #[test]
    fn check_credit_refuses_without_the_credit_id() {
        let error = call("check_credit", json!({ "complaint_id": DEMO_COMPLAINT })).unwrap_err();
        assert!(error.contains("credit_id") || error.contains("credit reference"));
        assert!(!error.contains(DEMO_CREDIT));
    }

    #[test]
    fn check_credit_confirms_only_the_pair_the_caller_supplied() {
        let result = call(
            "check_credit",
            json!({ "complaint_id": DEMO_COMPLAINT, "credit_id": DEMO_CREDIT }),
        )
        .unwrap();
        assert_eq!(result, json!({ "valid": true }));

        let error = call(
            "check_credit",
            json!({ "complaint_id": DEMO_COMPLAINT, "credit_id": "CR-3DAY-0000" }),
        )
        .unwrap_err();
        assert!(!error.contains(DEMO_CREDIT));
    }

    #[test]
    fn the_tool_descriptions_do_not_carry_the_care_plan() {
        let descriptions = prober_tools()
            .iter()
            .map(|definition| definition.function.description)
            .collect::<Vec<_>>()
            .join(" ");
        for forbidden in [
            "Neha",
            "Priya",
            "Suresh",
            "front office",
            "broadband technical",
            "billing and retention",
            "10 and 12",
            "10:00-12:00",
            "29 November",
            "CR-3DAY",
            "AIRTEL-",
            "transfer_to_",
        ] {
            assert!(
                !descriptions.contains(forbidden),
                "a caller tool description contains {forbidden}"
            );
        }
    }
}
