-- Schema v2: soft delete replaces the per-item archived flag (kept for history).
ALTER TABLE item_revs ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;

DROP VIEW item_current;
CREATE VIEW item_current AS
SELECT i.id, i.board_id, r.rev, r.title, r.description, r.status, r.note, r.rank, r.archived, r.deleted,
       (SELECT t1.at FROM item_revs r1 JOIN txns t1 ON t1.id = r1.txn_id
         WHERE r1.item_id = i.id AND r1.rev = 1) AS created_at,
       t.at AS updated_at, t.actor AS updated_by
FROM items i
JOIN item_revs r ON r.item_id = i.id
  AND r.rev = (SELECT MAX(rev) FROM item_revs WHERE item_id = i.id)
JOIN txns t ON t.id = r.txn_id;
