use sqlx::PgPool;
use utopia_store::reasoning::{
    due_for_inference, finish_scheduled_inference, start_scheduled_inference,
};
use uuid::Uuid;

#[tokio::test]
async fn only_committed_assertions_survive_an_inflight_success() -> anyhow::Result<()> {
    let Some(url) = utopia_store::test_db::url() else {
        return Ok(());
    };
    let pool = PgPool::connect(&url).await?;
    let [org, workspace, kb, other, entity, fact] = std::array::from_fn(|_| Uuid::new_v4());
    sqlx::query("INSERT INTO organizations(id,name) VALUES ($1,'Freshness fixture')")
        .bind(org)
        .execute(&pool)
        .await?;
    let result: anyhow::Result<()> = async {
        sqlx::query("INSERT INTO workspaces(id,org_id,name) VALUES ($1,$2,'Synthetic')")
            .bind(workspace)
            .bind(org)
            .execute(&pool)
            .await?;
        sqlx::query(
            "INSERT INTO knowledge_bases(id,workspace_id,name,materialize_inferences) VALUES
             ($1,$3,'Freshness QA',true),($2,$3,'Other KB',false)",
        )
        .bind(kb)
        .bind(other)
        .bind(workspace)
        .execute(&pool)
        .await?;
        sqlx::query(
            "INSERT INTO entities(id,kb_id,canonical_name) VALUES ($1,$2,'Synthetic entity')",
        )
        .bind(entity)
        .bind(kb)
        .execute(&pool)
        .await?;
        assert!(due_for_inference(&pool).await?.contains(&kb));
        assert_eq!(start_scheduled_inference(&pool, other).await?, None);
        let before = start_scheduled_inference(&pool, kb).await?.unwrap();
        assert!(!due_for_inference(&pool).await?.contains(&kb)); // cooldown before success

        let mut write = pool.begin().await?;
        sqlx::query("INSERT INTO facts(id,kb_id,subject_id,object_value) VALUES ($1,$2,$3,'42')")
            .bind(fact)
            .bind(kb)
            .bind(entity)
            .execute(&mut *write)
            .await?;
        write.commit().await?;
        finish_scheduled_inference(&pool, kb, before).await?;
        assert!(due_for_inference(&pool).await?.contains(&kb));

        let next = start_scheduled_inference(&pool, kb).await?.unwrap();
        assert_eq!(next, before + 1);
        let mut rollback = pool.begin().await?;
        sqlx::query("UPDATE facts SET invalidated_at=now() WHERE id=$1")
            .bind(fact)
            .execute(&mut *rollback)
            .await?;
        rollback.rollback().await?;
        finish_scheduled_inference(&pool, kb, next).await?;
        assert!(!due_for_inference(&pool).await?.contains(&kb));

        sqlx::query("UPDATE facts SET invalidated_at=now() WHERE id=$1")
            .bind(fact)
            .execute(&pool)
            .await?;
        let failed = start_scheduled_inference(&pool, kb).await?.unwrap();
        assert_eq!(failed, next + 1);
        assert!(!due_for_inference(&pool).await?.contains(&kb));
        sqlx::query(
            "UPDATE knowledge_bases SET last_inference_attempt_at=now()-interval '1 day',
                     last_inference_at=now()-interval '2 days' WHERE id=$1",
        )
        .bind(kb)
        .execute(&pool)
        .await?;
        assert!(due_for_inference(&pool).await?.contains(&kb));
        Ok(())
    }
    .await;
    sqlx::query("DELETE FROM organizations WHERE id=$1")
        .bind(org)
        .execute(&pool)
        .await?;
    result
}
