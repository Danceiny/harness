def refund(db, order):
    db.execute("UPDATE billing_invoice SET refunded = 1 WHERE order_id = ?", [order])
