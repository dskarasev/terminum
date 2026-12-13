// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
use super::*;
use super::super::{engine_tests::{Fixture, NOW, PROJECT}, register_tests};
use crate::tasks::auto;

fn fixture(name: &str) -> Fixture {
    let f = Fixture::new(name);
    register_tests::enabled(&f,json!({}));
    f.agent("worker");
    f.write("UPDATE projects SET auto_on=1,auto_mode='order',auto_default='worker',auto_wait_minutes=0,
        auto_severities='[\"P0\"]' WHERE id=?1", [PROJECT]);
    f.write("INSERT INTO project_integration(project,is_on,target,check_line,publish_line,after_line,
        batch_most,check_minutes,agent_budget_minutes,red_rounds_most,prompt)
        VALUES (?1,1,'main','check','','',1,20,20,1,'')",[PROJECT]);
    f
}

fn sample(at: i64, value: f64) -> Sample {
    Sample {at, value, commit:"a".repeat(40)}
}

fn gate() -> Gate {
    Gate { since:NOW-DAY,nightly_since:None,events:vec![],history:vec!["a".repeat(40),"b".repeat(40)],
        samples:[("panel.failure".to_string(),vec![sample(NOW-DAY,1.),sample(NOW,1.)])].into() }
}

#[test]
fn ac298_one_attempt_rechecks_consent_scope_and_freshness() {
    let f=fixture("improve-pick");
    f.store.with(|tx| {
        let g=gate();
        assert_eq!(observe(tx,PROJECT,&g,NOW)?,None);
        let switch=|on:bool|tx.execute("UPDATE projects SET auto_improve=?1 WHERE id=?2",(on,PROJECT)).map_err(sql);
        switch(true)?;
        let slug=observe(tx,PROJECT,&g,NOW)?.unwrap();
        assert_eq!(observe(tx,PROJECT,&g,NOW)?,None);
        let c=auto::candidates(tx,PROJECT,&auto::setting(tx,PROJECT)?,NOW,None)?;
        assert_eq!(c.len(),1);
        assert_eq!(c[0].id,slug);
        let key=&c[0].key;
        assert!(!allowed(tx,PROJECT,key,NOW+3*DAY)?);
        let mut recovered=gate();
        recovered.samples.get_mut("panel.failure").unwrap().push(sample(NOW+1,0.));
        observe(tx,PROJECT,&recovered,NOW+1)?;
        assert!(!allowed(tx,PROJECT,key,NOW+1)?);
        observe(tx,PROJECT,&g,NOW)?;
        switch(false)?;
        assert!(!allowed(tx,PROJECT,key,NOW)?);
        switch(true)?;
        ops::log(tx,key,"human","comment","Stop",None,NOW)?;
        assert!(!allowed(tx,PROJECT,key,NOW)?);
        Ok(())
    }).unwrap();
}

#[test]
fn ac298_published_candidate_requires_fresh_comparable_evidence() {
    let f=fixture("improve-result");
    f.write("UPDATE projects SET auto_improve=1 WHERE id=?1",[PROJECT]);
    let mut g=gate();
    let task=f.store.with(|tx| {
        let id=observe(tx,PROJECT,&g,NOW)?.unwrap();
        let key=ops::get(tx,&id)?.key;
        started(tx,&key,NOW)?;
        assert!(!allowed(tx,PROJECT,&key,NOW)?);
        Ok(key)
    }).unwrap();
    f.transition(&task,NOW+1,"TODO","DONE");
    f.write("INSERT INTO integration_batches (id,project,number,tasks,base_sha,candidate_sha,state,created_at)
        VALUES(1,?1,1,'[]','base',?2,'published',?3)",(PROJECT,"b".repeat(40),NOW));
    f.event(&task,NOW+1,"dispatcher","comment","",Some(json!({"left":"landed","batch":1,"commit":"c".repeat(40)})));
    f.store.with(|tx| {
        for (i,(value,expected)) in [(0.,"insufficient_data"),(0.,"improved"),(1.,"improved"),(1.,"recurred")].into_iter().enumerate() {
            g.samples.get_mut("panel.failure").unwrap().push(sample(NOW+2+i as i64,value));
            evaluate(tx,PROJECT,&g)?;
            let result=&report(tx,PROJECT)?[0];
            assert_eq!(result["commit"],"b".repeat(40));
            assert_eq!(result["verdict"],expected);
        }
        Ok(())
    }).unwrap();
}

#[test]
fn ac298_slowdown_requires_a_baseline_and_two_material_misses() {
    let mut s=vec![sample(NOW-5,10.),sample(NOW-4,9.),sample(NOW-3,11.),sample(NOW-2,18.)];
    assert!(opportunity("echo_ms",&s,NOW).is_none());
    s.push(sample(NOW,17.));
    assert_eq!(opportunity("echo_ms",&s,NOW).unwrap().goal,11.);
    assert!(opportunity("test.seconds",&s,NOW).is_none());
}

#[test]
fn ac298_protected_measurements_and_failed_checks() {
    assert!(protected("scripts/bench_echo.py"));
    assert!(protected("terminumd/src/tasks/auto.rs"));
    assert!(!protected("terminumd/src/supervisor/impact.rs"));
    let mut g=gate();
    g.samples.insert("panel.seconds".into(),vec![sample(NOW-1,9.),sample(NOW,8.)]);
    g.samples.insert("panel.failure".into(),vec![sample(NOW-1,0.),sample(NOW,0.)]);
    assert!(clean_pair(&g,"panel.seconds"));
    g.samples.get_mut("panel.failure").unwrap().push(sample(NOW+1,1.));
    assert!(!clean_pair(&g,"panel.seconds"));
}

#[test]
fn ac298_a_failed_check_and_a_newer_good_reading_cancel_admission() {
    let f = fixture("improve-lost");
    f.write("UPDATE projects SET auto_improve=1 WHERE id=?1",[PROJECT]);
    f.store.with(|tx| {
        let slug=observe(tx,PROJECT,&gate(),NOW)?.unwrap();
        let task=ops::get(tx,&slug)?;
        assert!(allowed(tx,PROJECT,&task.key,NOW)?);
        invalidate(tx,PROJECT)?;
        assert!(!allowed(tx,PROJECT,&task.key,NOW+1)?);
        Ok(())
    }).unwrap();
}

#[test]
fn ac298_reuse_only_the_confirmed_dispatcher_bug() {
    let f=fixture("improve-red");
    f.write("UPDATE projects SET auto_improve=1 WHERE id=?1",[PROJECT]);
    f.store.with(|tx| {
        let t=ops::create(tx,"dispatcher",NewTask{title:"Bug: main red".into(),severity:Some("P1".into()),..Default::default()},NOW)?;
        tx.execute("UPDATE project_integration SET red_bug=?1 WHERE project=?2",(&t.key,PROJECT)).map_err(sql)?;
        confirmed_red(tx,PROJECT,&t.key,&["unrecognized".into()],NOW)?;
        assert!(!measured(tx,&t.key)?);
        confirmed_red(tx,PROJECT,&t.key,&["panel".into()],NOW)?;
        assert!(allowed(tx,PROJECT,&t.key,NOW)?);
        assert_eq!(report(tx,PROJECT)?[0]["task"],t.id);
        Ok(())
    }).unwrap();
}
