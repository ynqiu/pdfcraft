/// A queue can accept a PDF while its printer is waiting for someone to intervene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrinterAttention {
    NeedsPaper,
    PaperJam,
    Offline,
    Paused,
}

/// Read the queue's current device alerts after a successful submission. This does not
/// query jobs or contact the printer. A missing or slow scheduler leaves the receipt intact.
pub fn printer_attention(printer: &str) -> Option<PrinterAttention> {
    #[cfg(target_os = "macos")]
    {
        // lpstat accepts a comma-separated list here. Query just the queue we submitted to.
        let queue = super::queue_of(printer).filter(|queue| !queue.contains(','))?;
        let mut query = std::process::Command::new("/usr/bin/lpstat");
        // Apple CUPS follows the system UI language unless SOFTWARE is present.
        query.args(["-l", "-p", queue]).env("LC_ALL", "C").env("LANG", "C").env("SOFTWARE", "Craft");
        let output = super::output_within(&mut query, std::time::Duration::from_secs(2)).ok()?;
        queue_alerts(&String::from_utf8_lossy(&output), queue)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = printer;
        None
    }
}

// Alert values are IPP printer-state-reasons. Free-form printer messages are never displayed.
#[cfg(any(target_os = "macos", test))]
fn queue_alerts(listing: &str, queue: &str) -> Option<PrinterAttention> {
    let mut selected = false;
    for line in listing.lines() {
        if let Some(heading) = line.strip_prefix("printer ") {
            selected = heading.split_whitespace().next().is_some_and(|name| name.eq_ignore_ascii_case(queue));
        } else if selected && let Some(alerts) = line.trim_start().strip_prefix("Alerts:") {
            let has = |reason: &str| {
                alerts.split_ascii_whitespace().any(|value| {
                    let base = ["-error", "-warning", "-report"].iter().find_map(|suffix| value.strip_suffix(suffix)).unwrap_or(value);
                    base == reason
                })
            };
            return if has("media-jam") {
                Some(PrinterAttention::PaperJam)
            } else if has("offline") {
                Some(PrinterAttention::Offline)
            } else if has("media-empty") || has("media-needed") {
                Some(PrinterAttention::NeedsPaper)
            } else if has("paused") {
                Some(PrinterAttention::Paused)
            } else {
                None
            };
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_only_the_selected_queues_actionable_alerts() {
        let listing = "printer Studio is idle.\n\tAlerts: other-warning offline-report\n\
            printer Studio_A is printing.\n\tAlerts: cups-waiting-for-job-completed media-empty-error media-needed\n\
            printer Studio_B is idle.\n\tAlerts: media-low-warning\n";
        assert_eq!(queue_alerts(listing, "Studio_A"), Some(PrinterAttention::NeedsPaper));
        assert_eq!(queue_alerts(listing, "studio"), Some(PrinterAttention::Offline));
        assert_eq!(queue_alerts(listing, "Studio_B"), None);
        assert_eq!(queue_alerts(listing, "missing"), None);
    }
}
