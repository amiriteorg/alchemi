test.only("checkout", () => expect(total([])).toBe(0));
test("tax", () => expect(tax(10)).toBe(2));
