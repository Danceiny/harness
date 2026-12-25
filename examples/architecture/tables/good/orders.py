def refund(billing, order):
    billing.request_refund(order)


def invoices(db):
    return db.execute("SELECT id FROM billing_invoice")
