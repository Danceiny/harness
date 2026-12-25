from shop.infrastructure.db import session


def total(order):
    return session.query(order).sum()
