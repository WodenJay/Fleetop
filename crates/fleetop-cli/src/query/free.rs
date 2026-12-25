use crate::{
    Options,
    output::{self, Error},
};
use fleetop_core::summary::FreeServer;

pub(super) const HELP: &str = "List confirmed free accelerators by server and vendor.

Usage: fleetop free [OPTIONS] [ALIAS...]

Arguments:
  ALIAS...          SSH aliases (default: all unhidden servers)

Options:
  --group NAME      Select an original group. Repeat to combine groups.
                    Cannot be used with aliases.
  --pinned          Limit the selection to pinned servers
{filter_help}
  --model TEXT      Match part of the model only, ignoring case
  --min-count N     Require at least N matching devices from one vendor on
                    one server (positive integer, default: 1)
  --min-memory SIZE Require at least this much measured memory remaining on
                    each device (positive integer in MiB or GiB; 1 GiB = 1024 MiB).
                    Without this option, unknown memory is allowed.
{watch_help}
  --fresh           Wait for a completed sample after this request
  --timeout SEC     Maximum wait across servers, positive seconds (default: 15)
                    Both options apply to the first round of a watch.
  --share           Print the desktop copy text without changing the clipboard.
                    Cannot be used with --json.
  --require-match   Exit with code 5 instead of 0 when no devices match
  --json            Print complete results as JSON, including diagnostics
  --wide            Show full table values without truncation
  --no-color        Disable terminal color (also set NO_COLOR)
  -h, --help        Show this guide

Starts background monitoring for all unhidden servers. Named hidden servers
are monitored only for the query or watch. Reuses connected samples up to
15 seconds old. Free requires complete process visibility, no
non-ignored jobs and no positive utilization. Use alert add for a lasting
notification.

Examples:
  fleetop free --model H100 --min-count 2 --min-memory 64GiB
  fleetop free train eval --fresh --json
  fleetop free --watch --count 10";

pub(super) fn report(
    options: &Options,
    servers: &[FreeServer],
    share: bool,
    outcome: &str,
    errors: &[Error],
) {
    if share {
        if let Some(text) = fleetop_core::summary::share_text(servers) {
            output::line(text);
        }
    } else if options.json {
        output::report(
            "free",
            outcome,
            serde_json::json!({"servers":servers}),
            errors,
        );
    } else {
        let rows = servers.iter().flat_map(|s| {
            s.vendors.iter().flat_map(move |(vendor, ids)| {
                ids.iter()
                    .map(move |id| [Some(s.alias), Some(vendor.label()), Some(*id)])
            })
        });
        output::table(options, ["Alias", "Vendor", "Device"], rows);
    }
}
