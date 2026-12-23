//! Desktop notifications. A click opens the pull request.

use pr2bar_core::changes::ChangeEvent;

/// Notification servers on Linux read the body as markup, and a pull request's title is written by whoever opened it:
/// `<a href=…>` must show as text, not as a link.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn show(events: &[ChangeEvent], open: impl Fn(String) + Send + Clone + 'static) {
    for event in events.iter().cloned() {
        let open = open.clone();
        // Waiting for the click blocks, so each one has its own thread.
        std::thread::spawn(move || {
            let mut n = notify_rust::Notification::new();
            n.appname("pr2bar").icon("pr2bar").summary(&format!("{}: {}", event.subtitle, event.title)).body(&plain(&event.body));
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                if !event.url.is_empty() {
                    n.action("default", "Open");
                }
                if let Ok(handle) = n.show() {
                    handle.wait_for_action(|action| {
                        if action == "default" {
                            open(event.url.clone());
                        }
                    });
                }
            }
            #[cfg(not(all(unix, not(target_os = "macos"))))]
            {
                let _ = n.show();
                let _ = open;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn titles_are_text() {
        assert_eq!(super::plain("Fix <a href=\"http://x\">this</a> & that"), "Fix &lt;a href=\"http://x\"&gt;this&lt;/a&gt; &amp; that");
    }
}
