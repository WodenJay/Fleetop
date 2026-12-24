use crate::output::Error;
use fleetop_core::{
    filter::Filter,
    model::{Occupancy, Vendor},
    settings::GroupScope,
};

pub fn help(command: &str) -> String {
    let mut help = String::from(
        "  --search TEXT     Literal substring, ignoring case: alias, display name,
                    vendor, device label, model",
    );
    if command != "free" {
        help.push_str(
            ", user or full command.
                    Searches do not reveal arguments.
  --mine            Match work by this server's SSH login
  --user NAME       Exact login name; cannot be combined with --mine",
        );
    } else {
        help.push('.');
    }
    help.push_str("\n  --vendor NAME     Select nvidia, amd, ascend or tpu. Filters intersect.");
    help
}

fn memory_mib(value: &str) -> Option<u64> {
    let (amount, unit) = value.split_at(value.find(|c: char| !c.is_ascii_digit())?);
    let scale = match unit.to_ascii_lowercase().as_str() {
        "mib" => 1,
        "gib" => 1024,
        _ => return None,
    };
    amount
        .parse::<std::num::NonZeroU64>()
        .ok()?
        .get()
        .checked_mul(scale)
}

pub fn flag(
    command: &str,
    arg: &str,
    args: &mut std::iter::Peekable<std::vec::IntoIter<String>>,
    scope: &mut GroupScope,
    filter: &mut Filter,
    errors: &mut Vec<Error>,
) -> bool {
    let users = matches!(command, "status" | "devices" | "ps");
    match arg {
        "--pinned" => scope.pinned = true,
        "--mine" if users => filter.mine = true,
        "--search" | "--group" | "--model" | "--user" | "--state" | "--vendor" | "--min-count"
        | "--min-memory" => {
            let threshold = matches!(arg, "--min-count" | "--min-memory");
            if threshold && command != "free" {
                return false;
            }
            let Some(value) = args
                .next_if(|s| {
                    !s.starts_with('-')
                        || (threshold && s.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
                })
                .filter(|s| !s.trim().is_empty())
            else {
                errors.push(Error::input(format!("{arg} needs a non-empty value.")));
                return true;
            };
            let repeated = match arg {
                "--group" => {
                    scope.groups.push(value);
                    return true;
                }
                "--search" => filter.search.replace(value).is_some(),
                "--user" if users => filter.user.replace(value).is_some(),
                "--model" if matches!(command, "devices" | "free") => {
                    filter.model.replace(value).is_some()
                }
                "--min-memory" => {
                    let Some(mib) = memory_mib(&value) else {
                        errors.push(Error::input(
                            "--min-memory requires a positive integer with MiB or GiB, e.g. 16GiB.",
                        ));
                        return true;
                    };
                    filter.min_memory_mib.replace(mib).is_some()
                }
                "--min-count" => {
                    let Ok(count) = value.parse() else {
                        errors.push(Error::input("--min-count requires a positive integer."));
                        return true;
                    };
                    filter.min_count.replace(count).is_some()
                }
                "--vendor" if command != "hosts" => {
                    let vendor = match value.as_str() {
                        "nvidia" => Vendor::Nvidia,
                        "amd" => Vendor::Amd,
                        "ascend" => Vendor::Ascend,
                        "tpu" => Vendor::Tpu,
                        _ => {
                            errors.push(Error::input(
                                "--vendor requires nvidia, amd, ascend or tpu.",
                            ));
                            return true;
                        }
                    };
                    filter.vendor.replace(vendor).is_some()
                }
                "--state" if command == "devices" => {
                    let state = match value.as_str() {
                        "free" => Occupancy::Free,
                        "taken" => Occupancy::Taken,
                        "unknown" => Occupancy::Unknown,
                        _ => {
                            errors.push(Error::input("--state requires free, taken or unknown."));
                            return true;
                        }
                    };
                    filter.state.replace(state).is_some()
                }
                _ => return false,
            };
            if repeated {
                errors.push(Error::input(format!("Use {arg} only once.")));
            }
        }
        _ => return false,
    }
    true
}
