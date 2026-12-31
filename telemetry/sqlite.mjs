import { DatabaseSync } from 'node:sqlite';
import { readFileSync } from 'node:fs';

// D1-shaped adapter shared by the self-hosted service and SQL integration tests.
export function open(filename) {
    const db = new DatabaseSync(filename);
    db.exec(readFileSync(new URL('./schema.sql', import.meta.url), 'utf8'));
    function prepare(sql, args = []) {
        const statement = db.prepare(sql);
        return {
            bind: (...params) => prepare(sql, params),
            first: () => statement.get(...args),
            run: () => ({ meta: statement.run(...args) }),
            all: () => ({ results: statement.all(...args) }),
        };
    }
    return {
        prepare,
        close: () => db.close(),
        batch(statements) {
            db.exec('BEGIN IMMEDIATE');
            try {
                const results = statements.map((s) => s.all());
                db.exec('COMMIT');
                return results;
            } catch (e) {
                db.exec('ROLLBACK');
                throw e;
            }
        },
    };
}
