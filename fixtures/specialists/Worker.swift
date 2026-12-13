import Foundation

func slowWork() {
    Thread.sleep(forTimeInterval: 0.1)
}

func quickWork() {
    _ = 1
}

@MainActor
func refresh() {
    slowWork()
}

@MainActor
func refreshImmediately() {
    quickWork()
}
