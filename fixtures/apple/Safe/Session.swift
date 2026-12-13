import Foundation
import AVFoundation

func configure(_ enabled: Bool, load: () throws -> Void) throws {
    let configuration = URLSessionConfiguration.default
    configuration.tlsMinimumSupportedProtocolVersion = .TLSv12
    UserDefaults.standard.set(enabled, forKey: "passwordHintsEnabled")
    UserDefaults.standard.set(nil, forKey: "password")
    do {
        try load()
    } catch { throw error }
    AVCaptureDevice.requestAccess(for: .video) { _ in }
    // UserDefaults.standard.set(value, forKey: "password")
    _ = "do { try load() } catch {}"
}
