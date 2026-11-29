//! The caller's own deterministic tools. This copy is intentional: the caller
//! and care agents share no crate except `seedha-line-protocol`.

use std::collections::BTreeMap;

use seedha_line_protocol::ReferenceCheck;
use serde::Serialize;
use serde_json::{json, Value};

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
            "check_reference",
            "Confirm a reference you heard on the call. Supply the kind from your brief and the exact reference. For a paired reference, also supply the second reference. The result never reveals a reference you did not supply.",
            json!({
                "kind": {
                    "type": "string",
                    "description": "The kind named in your brief, for example complaint, credit, cancellation, order, or visit"
                },
                "reference": {
                    "type": "string",
                    "description": "The reference you heard on the call"
                },
                "paired_with": {
                    "type": "string",
                    "description": "The second reference for a paired check, when the brief says the kind is paired"
                }
            }),
            &["kind", "reference"],
        ),
    ]
}

#[derive(Debug, Clone, Default)]
pub struct CallerTools {
    pub facts: BTreeMap<String, String>,
    pub checks: Vec<ReferenceCheck>,
}

impl CallerTools {
    pub fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        if !args.is_object() {
            return Err(format!("{name}: arguments must be a JSON object"));
        }
        match name {
            "lookup_customer" => {
                let phone = required_str(&args, "phone")?;
                if normalize_phone(&phone) != normalize_phone(&self.fact("registered_mobile")) {
                    return Err(format!("no customer found for phone {phone:?}"));
                }
                Ok(json!({
                    "name": self.fact("customer_name"),
                    "phone": self.fact("registered_mobile"),
                    "plan": self.fact("plan"),
                    "status": self.fact("status"),
                    "address": self.fact("address"),
                }))
            }
            "check_reference" => {
                let kind = required_str(&args, "kind")?.to_lowercase();
                let reference = required_str(&args, "reference")?;
                let paired = args
                    .get("paired_with")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty());
                let Some(check) = self
                    .checks
                    .iter()
                    .find(|check| check.kind.eq_ignore_ascii_case(&kind))
                else {
                    return Err(format!("no {kind} reference is expected on this call"));
                };
                let valid = match check.pair_hash {
                    Some(pair) => paired.is_some_and(|paired| {
                        pair_hash(paired, &reference) == pair
                            || pair_hash(&reference, paired) == pair
                    }),
                    None => reference_hash(&reference) == check.hash,
                };
                if valid {
                    Ok(json!({
                        "valid": true,
                        "kind": check.kind,
                        "status": check.status,
                    }))
                } else if check.pair_hash.is_some() {
                    Err("the two references do not match".into())
                } else {
                    Err("the reference does not match this call".into())
                }
            }
            other => Err(format!("unknown tool {other:?}")),
        }
    }

    fn fact(&self, key: &str) -> String {
        self.facts.get(key).cloned().unwrap_or_default()
    }
}

fn required_str(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("missing or empty required argument {key:?}"))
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

pub fn reference_hash(reference: &str) -> u64 {
    hash_reference(&normalize_reference(reference))
}

pub fn pair_hash(first: &str, second: &str) -> u64 {
    hash_reference(&format!(
        "{}|{}",
        normalize_reference(first),
        normalize_reference(second)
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

    fn tools() -> CallerTools {
        CallerTools {
            facts: [
                ("customer_name".to_string(), "Ravi Kumar".to_string()),
                ("registered_mobile".to_string(), "98123 45678".to_string()),
                (
                    "plan".to_string(),
                    "Airtel Xstream Fiber 200 Mbps".to_string(),
                ),
                ("status".to_string(), "active".to_string()),
                ("address".to_string(), "Indiranagar, Bengaluru".to_string()),
            ]
            .into_iter()
            .collect(),
            checks: vec![
                ReferenceCheck {
                    kind: "complaint".into(),
                    hash: reference_hash(DEMO_COMPLAINT),
                    pair_hash: None,
                    status: "open".into(),
                },
                ReferenceCheck {
                    kind: "credit".into(),
                    hash: reference_hash(DEMO_COMPLAINT),
                    pair_hash: Some(pair_hash(DEMO_COMPLAINT, DEMO_CREDIT)),
                    status: "approved".into(),
                },
            ],
        }
    }

    #[test]
    fn the_hashes_match_the_protocol_constants() {
        assert_eq!(reference_hash(DEMO_COMPLAINT), 0x88b0_836d_1f75_a309);
        assert_eq!(
            pair_hash(DEMO_COMPLAINT, DEMO_CREDIT),
            0x3c48_0105_c759_f82e
        );
        assert_eq!(
            reference_hash("airtel 4821"),
            reference_hash(DEMO_COMPLAINT)
        );
    }

    #[test]
    fn the_profile_has_no_complaint_or_credit() {
        let profile = tools()
            .call("lookup_customer", json!({ "phone": "98123 45678" }))
            .unwrap();
        assert!(profile.get("credit").is_none());
        assert!(profile.get("complaint_id").is_none());
    }

    #[test]
    fn a_reference_is_confirmed_only_after_it_was_heard() {
        let result = tools()
            .call(
                "check_reference",
                json!({ "kind": "complaint", "reference": DEMO_COMPLAINT }),
            )
            .unwrap();
        assert_eq!(result["valid"], true);

        let error = tools()
            .call(
                "check_reference",
                json!({ "kind": "complaint", "reference": "AIRTEL-0000" }),
            )
            .unwrap_err();
        assert!(!error.contains(DEMO_COMPLAINT));
    }

    #[test]
    fn a_paired_reference_needs_both_parts() {
        let error = tools()
            .call(
                "check_reference",
                json!({ "kind": "credit", "reference": DEMO_CREDIT }),
            )
            .unwrap_err();
        assert!(error.contains("do not match"));

        let result = tools()
            .call(
                "check_reference",
                json!({
                    "kind": "credit",
                    "reference": DEMO_CREDIT,
                    "paired_with": DEMO_COMPLAINT,
                }),
            )
            .unwrap();
        assert_eq!(result["valid"], true);
    }

    #[test]
    fn an_unknown_kind_is_rejected() {
        let error = tools()
            .call(
                "check_reference",
                json!({ "kind": "order", "reference": "ORDER-5521" }),
            )
            .unwrap_err();
        assert!(error.contains("no order reference"));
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
            "29 November",
            "CR-3DAY",
            "AIRTEL-",
            "transfer",
        ] {
            assert!(
                !descriptions.contains(forbidden),
                "a caller tool description contains {forbidden}"
            );
        }
    }
}
