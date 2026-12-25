use crate::output::Error;
use fleetop_core::{
    filter::{Filter, memory_mib, vendor},
    model::Occupancy,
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

pub fn flag(
    command: &str,
    arg: &str,
    args: &mut std::iter::Peekable<std::vec::IntoIter<String>>,
    scope: &mut GroupScope,
    filter: &mut Filter,
    errors: &mut Vec<Error>,
) -> bool {
    // Only consume a value once the command has accepted the option.
    let mut value = || {
        let threshold = matches!(arg, "--min-count" | "--min-memory");
        args.next_if(|s| {
            !s.starts_with('-')
                || (threshold && s.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
        })
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Error::input(format!("{arg} needs a non-empty value.")))
    };
    let repeated = match (arg, command) {
        (_, "inspect") => return false,
        ("--pinned" | "--search", "alert add") | ("--vendor", "hosts") => return false,
        ("--pinned", _) => {
            scope.pinned = true;
            return true;
        }
        ("--mine", "status" | "devices" | "ps") => {
            filter.mine = true;
            return true;
        }
        ("--group", _) => value().map(|name| {
            scope.groups.push(name);
            false
        }),
        ("--search", _) => value().map(|s| filter.search.replace(s).is_some()),
        ("--user", "status" | "devices" | "ps") => {
            value().map(|s| filter.user.replace(s).is_some())
        }
        ("--model", "devices" | "free" | "alert add") => {
            value().map(|s| filter.model.replace(s).is_some())
        }
        ("--min-memory", "free" | "alert add") => value().and_then(|s| {
            let mib = memory_mib(&s).ok_or_else(|| {
                Error::input(
                    "--min-memory requires a positive integer with MiB or GiB, e.g. 16GiB.",
                )
            })?;
            Ok(filter.min_memory_mib.replace(mib).is_some())
        }),
        ("--min-count", "free" | "alert add") => value().and_then(|s| {
            let count = s
                .parse()
                .map_err(|_| Error::input("--min-count requires a positive integer."))?;
            Ok(filter.min_count.replace(count).is_some())
        }),
        ("--vendor", _) => value().and_then(|s| {
            let vendor = vendor(&s)
                .ok_or_else(|| Error::input("--vendor requires nvidia, amd, ascend or tpu."))?;
            Ok(filter.vendor.replace(vendor).is_some())
        }),
        ("--state", "devices") => value().and_then(|s| {
            let state = match s.as_str() {
                "free" => Occupancy::Free,
                "taken" => Occupancy::Taken,
                "unknown" => Occupancy::Unknown,
                _ => return Err(Error::input("--state requires free, taken or unknown.")),
            };
            Ok(filter.state.replace(state).is_some())
        }),
        _ => return false,
    };
    match repeated {
        Ok(true) => errors.push(Error::input(format!("Use {arg} only once."))),
        Err(error) => errors.push(error),
        Ok(false) => (),
    }
    true
}
