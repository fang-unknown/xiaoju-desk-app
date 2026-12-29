import SwiftUI

@main
struct XiaoJuDeskApp: App {
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            OledWebView()
                .ignoresSafeArea()
                .background(Color.black)
                .statusBarHidden(true)
                .persistentSystemOverlays(.hidden)
                .task(id: phase) {
                    guard phase == .active else { return }
                    while !Task.isCancelled {
                        TelemetryClient.shared.heartbeat()
                        do { try await Task.sleep(nanoseconds: 900_000_000_000) }
                        catch { return }
                    }
                }
                .onAppear {
                    TelemetryClient.shared.checkForUpdates(manual: false)
                }
        }
    }
}
