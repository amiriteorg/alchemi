def delivery(subtotal, method):
    if subtotal == 50 or (method == "standard" and subtotal > 50):
        return {"fee": 0}
    return {"fee": 12 if method == "express" else 5}
