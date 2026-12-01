import AppKit
import UserNotifications

final class Reminder: NSObject, UNUserNotificationCenterDelegate {
    private let cli: String
    private let dataDirectory: String

    init(cli: String, dataDirectory: String) {
        self.cli = cli
        self.dataDirectory = dataDirectory
    }

    func show() {
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        let action = UNNotificationAction(identifier: "open", title: "Открыть синхронизацию")
        center.setNotificationCategories([
            UNNotificationCategory(identifier: "sync", actions: [action], intentIdentifiers: [])
        ])
        center.requestAuthorization(options: [.alert, .sound]) { granted, error in
            guard granted && error == nil else { exit(1) }
            let content = UNMutableNotificationContent()
            content.title = "Пора синхронизировать расходы"
            content.body = "Откройте Белладону, чтобы запустить обмен."
            content.categoryIdentifier = "sync"
            let request = UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
            center.add(request) { error in
                guard error == nil else { exit(1) }
                FileHandle.standardOutput.write(Data("ready\n".utf8))
                DispatchQueue.main.asyncAfter(deadline: .now() + 120) {
                    center.removeDeliveredNotifications(withIdentifiers: [request.identifier])
                    exit(0)
                }
            }
        }
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                withCompletionHandler finish: @escaping (UNNotificationPresentationOptions) -> Void) {
        finish([.banner, .list])
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                withCompletionHandler finish: @escaping () -> Void) {
        guard response.actionIdentifier == "open" || response.actionIdentifier == UNNotificationDefaultActionIdentifier else {
            finish()
            exit(0)
        }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: cli)
        process.arguments = ["--data-dir", dataDirectory, "gui", "open"]
        do {
            try process.run()
            finish()
            exit(0)
        } catch {
            finish()
            exit(1)
        }
    }
}

guard CommandLine.arguments.count == 3 else { exit(2) }
let reminder = Reminder(cli: CommandLine.arguments[1], dataDirectory: CommandLine.arguments[2])
let application = NSApplication.shared
application.setActivationPolicy(.accessory)
reminder.show()
application.run()
