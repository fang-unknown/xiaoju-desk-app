import SwiftUI

@main
struct XiaoJuDeskApp: App {
    var body: some Scene {
        WindowGroup {
            OledWebView()
                .ignoresSafeArea()
                .background(Color.black)
                .statusBarHidden(true)
                .persistentSystemOverlays(.hidden)
                .onAppear {
                    TelemetryClient.shared.checkForUpdates(manual: false)
                }
        }
    }
}
