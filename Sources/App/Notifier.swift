#if canImport(AppKit)
import AppKit
import UserNotifications

/// Shows status changes as macOS notifications. Clicking one opens the pull request.
final class Notifier: NSObject, UNUserNotificationCenterDelegate {
    enum Permission { case allowed, denied, unavailable }

    override init() {
        super.init()
        UNUserNotificationCenter.current().delegate = self
    }

    func requestPermission(_ done: @escaping (Permission) -> Void) {
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { _, _ in
            self.permission(done)
        }
    }

    func permission(_ done: @escaping (Permission) -> Void) {
        UNUserNotificationCenter.current().getNotificationSettings { settings in
            let result: Permission
            switch settings.authorizationStatus {
            case .denied: result = .denied
            case .notDetermined: result = .unavailable
            default: result = .allowed
            }
            DispatchQueue.main.async { done(result) }
        }
    }

    func show(_ events: [ChangeEvent]) {
        permission { permission in
            for event in events {
                switch permission {
                case .allowed: self.post(event)
                case .unavailable: self.postWithScript(event)
                case .denied: break
                }
            }
        }
    }

    private func post(_ event: ChangeEvent) {
        let content = UNMutableNotificationContent()
        content.title = event.title
        content.subtitle = event.subtitle
        content.body = event.body
        content.threadIdentifier = event.key
        content.userInfo = ["url": event.url]
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
    }

    /// For Macs where the system won't register a self-built app for notifications.
    private func postWithScript(_ event: ChangeEvent) {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        p.arguments = ["-e", "on run argv", "-e",
                       "display notification (item 1 of argv) with title (item 2 of argv) subtitle (item 3 of argv)",
                       "-e", "end run", event.body, event.title, event.subtitle]
        try? p.run()
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        completionHandler([.banner, .list])
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                withCompletionHandler completionHandler: @escaping () -> Void) {
        if let link = PRLink.find(in: response.notification.request.content.userInfo["url"] as? String ?? "").first,
           let url = URL(string: link.url) {
            DispatchQueue.main.async { NSWorkspace.shared.open(url) }
        }
        completionHandler()
    }
}
#endif
