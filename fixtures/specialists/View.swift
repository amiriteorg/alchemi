@MainActor
func update() {
    slowWork()
    quickWork()
}

// @MainActor
func background() {
    slowWork()
}
