-- Schema v5: items put out of sight until they close.
ALTER TABLE item_revs ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;

DROP VIEW item_current;
CREATE VIEW item_current AS
SELECT i.id, i.number, i.board_id, r.rev, r.title, r.description, r.status, r.note, r.deleted,
       r.waiting, r.closed, r.ticket, r.doc, r.pr, r.hidden,
       (SELECT t1.at FROM item_revs r1 JOIN txns t1 ON t1.id = r1.txn_id
         WHERE r1.item_id = i.id AND r1.rev = 1) AS created_at,
       -- Bookkeeping by brd itself isn't a change to the item.
       COALESCE((SELECT MAX(t2.at) FROM item_revs r2 JOIN txns t2 ON t2.id = r2.txn_id
         WHERE r2.item_id = i.id AND t2.actor NOT IN ('migration', 'sync')), t.at) AS updated_at,
       t.actor AS updated_by
FROM items i
JOIN item_revs r ON r.item_id = i.id
  AND r.rev = (SELECT MAX(rev) FROM item_revs WHERE item_id = i.id)
JOIN txns t ON t.id = r.txn_id;
