struct Size {
    static func area(_ side: Int) -> Int { side * side }
}

extension Size {
    static func twice(_ side: Int) -> Int { area(side) * 2 }
}
