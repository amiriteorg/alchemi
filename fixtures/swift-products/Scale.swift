func scaled(_ value: Double, _ scale: Double) -> Double {
    let each = scale
    func square(_ n: Double) -> Double { n / (each * each) }
    func cube(_ n: Double) -> Double { n / (each * each * each) }
    return square(value) + cube(value)
}
