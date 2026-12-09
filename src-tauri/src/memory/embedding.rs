//! Historical vector encoding used by the v20 database upgrade.
use rusqlite::params;

pub(crate) const SPACE: &str = "bge-m3-int8-469da05-cls-512-q8-v2";
const DIMENSION: usize = 1024;
const PACKED_BYTES: usize = DIMENSION + size_of::<f32>();

/// Per-vector scale keeps the encoding independent of the corpus and the row
/// version. Invalid derived rows can be rebuilt from the authoritative source.
fn pack_vector(values: &[f32]) -> Option<Vec<u8>> {
    if values.len() != DIMENSION || values.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let maximum = values.iter().map(|value| value.abs()).fold(0.0, f32::max);
    let scale = maximum / 127.0;
    if scale < f32::MIN_POSITIVE {
        return None;
    }
    let mut packed = Vec::with_capacity(PACKED_BYTES);
    packed.extend_from_slice(&scale.to_le_bytes());
    packed.extend(
        values
            .iter()
            .map(|value| (value / scale).round() as i8 as u8),
    );
    Some(packed)
}

pub(crate) fn compact_v20_vectors(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    let mut select = conn.prepare("SELECT doc_rowid,bot_id,vector FROM memory_embeddings_v20")?;
    let mut rows = select.query([])?;
    let mut insert = conn.prepare(
        "INSERT INTO memory_embeddings(doc_rowid,bot_id,space,vector) VALUES(?1,?2,?3,?4)",
    )?;
    while let Some(row) = rows.next()? {
        let blob = row
            .get_ref(2)?
            .as_blob()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        if blob.len() != DIMENSION * size_of::<f32>() {
            continue;
        }
        let value = blob
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().expect("four bytes")))
            .collect::<Vec<_>>();
        if let Some(packed) = pack_vector(&value) {
            insert.execute(params![
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                SPACE,
                packed
            ])?;
        }
    }
    drop(rows);
    drop(select);
    drop(insert);
    conn.execute_batch("DROP TABLE memory_embeddings_v20")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::Db,
        memory::{MemoryDraft, UserMutation},
        models::id,
    };

    #[test]
    fn revoking_an_archived_memory_cleans_its_vector() {
        let db = Db::memory().unwrap();
        let store = db.memory_store();
        let scope = store.scope("hino").unwrap();
        let receipt = store
            .apply_user_mutation(
                &scope,
                UserMutation::Add {
                    operation_id: id(),
                    draft: MemoryDraft::fact("Hino 因为时间不足而搁置。", vec![]),
                },
            )
            .unwrap();
        let item_id = &receipt.affected_ids[0];
        store.sync_memory_index(&scope).unwrap();
        let mut vector = vec![0.0; DIMENSION];
        vector[0] = 1.0;
        let packed = pack_vector(&vector).unwrap();
        assert_eq!(packed.len(), PACKED_BYTES);
        assert_eq!(
            store
                .conn
                .execute(
                    "INSERT INTO memory_embeddings(doc_rowid,bot_id,space,vector)
                 SELECT doc_rowid,bot_id,?2,?3 FROM search_documents
                 WHERE kind='memory' AND source_id=?1",
                    params![item_id, SPACE, packed],
                )
                .unwrap(),
            1
        );
        let item = store.inspect(&scope, item_id).unwrap();
        store
            .apply_user_mutation(
                &scope,
                UserMutation::Delete {
                    operation_id: id(),
                    target: item.reference(),
                },
            )
            .unwrap();
        let count: i64 = store
            .conn
            .query_row("SELECT count(*) FROM memory_embeddings", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0);
    }
}
