import SwiftUI

@main
struct Demo: App {
  @State private var paid = false

  var body: some Scene {
    WindowGroup {
      VStack {
        Text("A long message about a synthetic checkout that should not be clipped")
          .font(.body).lineLimit(1).frame(width: 90)
        Button("Pay") { paid = true }.accessibilityIdentifier("pay")
        Button("Refund") {}.accessibilityIdentifier("refund")
        if paid { Text("Complete").accessibilityIdentifier("success") }
      }
    }
  }
}
