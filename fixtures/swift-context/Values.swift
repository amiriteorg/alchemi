import Foundation

func number(_ any: Any?) -> Double? {
    (any as? NSNumber)?.doubleValue
}

func readValue(_ key: String) -> Double? { number(key) }

struct Reading {
    var yield: Double?
    var score: Double?

    init() {
        yield = readValue("PRIVATE_FIELD")
    }
}
