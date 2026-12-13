func unsafeName(_ input: Any) -> String {
    input as! String
}

func unwrap(_ value: Int?) -> Int {
    value!
}

func read(_ operation: () throws -> Int) -> Int {
    try! operation()
}
