import Foundation
import AVFoundation

func configure(_ password: String, load: () throws -> Void) {
    let configuration = URLSessionConfiguration.ephemeral
    configuration.tlsMinimumSupportedProtocolVersion = .TLSv10
    UserDefaults.standard.set(password, forKey: "password")
    do {
        try load()
    } catch {}
    AVCaptureDevice.requestAccess(for: .video) { _ in }
}
