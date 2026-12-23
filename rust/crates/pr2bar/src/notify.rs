//! Desktop notifications. A click opens the pull request.

use pr2bar_core::changes::ChangeEvent;

pub fn show(events: &[ChangeEvent], open: impl Fn(String) + Send + Clone + 'static) {
    for event in events.iter().cloned() {
        let open = open.clone();
        // Waiting for the click blocks, so each one has its own thread.
        std::thread::spawn(move || {
            let mut n = notify_rust::Notification::new();
            n.appname("pr2bar").icon("pr2bar").summary(&format!("{}: {}", event.subtitle, event.title)).body(&event.body);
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
