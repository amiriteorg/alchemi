func checkedName(_ input: Any) -> String? {
    input as? String
}

func fallback(_ value: Int?) -> Int {
    value ?? 0
}

func propagate(_ operation: () throws -> Int) throws -> Int {
    try operation()
}

// try! and input as! String are examples in a comment.
let example = "value! try! call()"
