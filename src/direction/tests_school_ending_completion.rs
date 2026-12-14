use super::*;
const FIRST:&str="school-ending.00090780";const LAST:&str="school-ending.00090800";
fn base()->Director{Director::embedded().unwrap()}
fn tick(d:&mut Director){match d.gate{Gate::Message=>{d.advance();},Gate::Time{until_ms,..}=>{d.tick(until_ms.saturating_sub(d.now_ms));},Gate::Ready=>{d.pump();},ref g=>panic!("Unexpected {g:?}")}}
fn finish(mut d:Director)->Director{for _ in 0..3000{if d.gate==Gate::Finished{return d;}assert_ne!(d.gate,Gate::Choice);tick(&mut d);}panic!("Ending missing")}
fn export(d:&Director,pending:&PlaybackSnapshot,name:&str){if let Ok(folder)=std::env::var("CLANNAD_EXPORT_SCHOOL_ENDING_SAVES"){let path=std::path::Path::new(&folder);std::fs::create_dir_all(path).unwrap();let id=d.state.message.as_deref().unwrap();let mut e=crate::story::Engine::embedded().unwrap();e.seek(id).unwrap();let mut s=e.snapshot();s.direction=Some(d.snapshot());let mut actual=d.clone();let bookmark=if pending.state.message.as_deref()==Some(id){pending.clone()}else{actual.take_message_snapshot(id).expect("Actual final-message bookmark retained by playback")};s.direction_pending=Some(bookmark);s.review=true;crate::persistence::write_snapshot(&path.join(format!("{name}.json")),&s).unwrap();}}
#[test]
fn school_ending_completion_real_fresh_choices_guard_three_bookmarks_callee_return_and_no_new_progress(){
 let b=base();println!("COMMON_ENDING_FINGERPRINT {}",b.fingerprint);let e=crate::story::Engine::embedded().unwrap();assert_eq!(e.story.nodes.len(),101384);assert!(e.validate_reachable());b.validate_nodes(&e.story.nodes.iter().map(|n|n.id.clone()).collect::<Vec<_>>()).unwrap();
 let mut d=b.clone();d.seek("kappei.11027070").unwrap();assert_eq!(d.state.flags.get("@勝平バッド").copied().unwrap_or(0),0);let mut seen=Vec::new();let mut pending=None;let mut verifier=b.clone();for _ in 0..300{if d.state.message.as_deref()==Some(FIRST){break;}tick(&mut d);}assert_eq!(d.state.flags.get("@勝平バッド"),Some(&1));let flags=d.state.flags.clone();let music=d.state.music.clone();assert_eq!(d.state.date,"5月2日 · 第十九章");assert!(!d.state.date_visible());
 for id in[FIRST,"school-ending.00090790",LAST]{assert_eq!(d.state.message.as_deref(),Some(id));assert_eq!(d.state.resource,"BG009");assert!(d.state.portraits.is_empty());assert_eq!(d.state.effects.message_voice,None);assert_eq!(d.state.return_stack,vec![65195]);assert_eq!(d.state.flags,flags);assert_eq!(d.state.music,music);let saved=d.take_message_snapshot(id).unwrap();verifier.restore(saved.clone(),id).unwrap();assert_eq!(verifier.snapshot(),saved);export(&d,&saved,&format!("common-ending-{}",id.rsplit('.').next().unwrap()));pending=Some(saved);seen.push(id);tick(&mut d);}
 assert_eq!(seen.len(),3);assert_eq!(d.state.message.as_deref(),Some("school-ending.00090810"));assert!(d.state.return_stack.is_empty());assert_eq!(d.state.flags,flags);assert_eq!(d.state.music,music);export(&d,&d.snapshot(),"common-ending-after-return");let done=finish(d);export(&done,&pending.unwrap(),"common-ending-new-finished");println!("COMMON_ENDING_REAL_FRESH_CHOICES_BAD1_THREE_SOURCE_MESSAGES_BOOKMARKS_SHARED_RETURN_NO_FLAGS_ART_AUDIO_REWARD");
}
// Positions captured from historical revisions 89 and 90. The former
// chapter snapshots also contained every line of dialogue and are private.
fn original_positions() -> std::collections::HashMap<String,PlaybackSnapshot> {
    serde_json::from_str(include_str!("fixtures/ending-positions.json")).unwrap()
}

#[test]
fn school_ending_completion_actual_bad0_bypasses_and_old_live_bad1_resumes_three_old_finished_stays_closed() {
    let old = original_positions();
    let mut d = base();
    let previous = "school-ending.00090680";
    assert_eq!(old["in_route"].state.flags.get("@勝平バッド"),Some(&1));
    d.restore(old["in_route"].clone(), previous).unwrap();
    for _ in 0..20 {
        if d.state.message.as_deref() == Some(FIRST) { break; }
        tick(&mut d);
    }
    assert_eq!(d.state.message.as_deref(), Some(FIRST));
    let saved = &old["completed"];
    d.restore(saved.clone(), saved.state.message.as_deref().unwrap()).unwrap();
    assert_eq!(d.gate, Gate::Finished);
    assert_eq!(d.state, saved.state);
    assert_eq!(d.now_ms, saved.now_ms);

    d.seek(previous).unwrap();
    assert_eq!(d.state.flags.get("@勝平バッド").copied().unwrap_or(0),0);
    for _ in 0..20 {
        assert!(![FIRST,"school-ending.00090790",LAST].contains(&d.state.message.as_deref().unwrap()));
        if d.state.message.as_deref()==Some("school-ending.00090810"){ break; }
        tick(&mut d);
    }
    assert_eq!(d.state.message.as_deref(),Some("school-ending.00090810"));
    assert!(d.state.return_stack.is_empty());
}

#[test]
fn school_ending_completion_completed_no_fuko_exit_does_not_inherit_an_older_revision_continuation() {
    let old = original_positions();
    let mut d = base();
    assert_eq!(old["no_visit"].state.flags.get("@子育て編で風子来訪"), Some(&0));
    assert_eq!(old["no_visit_with_globals"].state.flags.get("@子育て編で風子来訪"), Some(&1));
    for (key,node) in [("no_visit","after-story.19140470"),("no_visit_with_globals","after-story.19140470"),("epilogue","after-story.19141800")] {
        let saved = &old[key];
        d.restore(saved.clone(),node).unwrap();
        assert_eq!(d.gate,Gate::Finished);
        assert_eq!(d.state,saved.state);
        assert_eq!(d.now_ms,saved.now_ms);
    }
}

#[test]
fn school_ending_completion_tv_film_plays_and_resumes_legacy_saves() {
    let id = "after-story.19140430";
    let mut direct = base();
    direct.seek(id).unwrap();
    let mut previous = direct.snapshot();
    previous.fingerprint = "92ba94672b3b5052".into();
    let mut restored = direct.clone();
    restored.restore(previous, id).unwrap();
    direct.advance();
    restored.advance();
    assert_eq!(restored.snapshot(), direct.snapshot());
    let start = direct.state.effects.true_credits.expect("TV ending did not start");
    assert_eq!(direct.state.music.resource.as_deref(), Some(crate::movies::TV_ENDING));
    assert_eq!(direct.now_ms, start);

    direct.tick(12000);
    let mut legacy = direct.snapshot();
    legacy.fingerprint = "5969dde81406d786".into();
    // The last line before the film advances without waiting for input.
    let film_node = "after-story.19140470";
    assert_eq!(legacy.state.message.as_deref(), Some(film_node));
    restored.restore(legacy, film_node).unwrap();
    assert_eq!(restored.snapshot(), direct.snapshot());
    restored.advance();
    assert_eq!(restored.now_ms, start + 12000);
    assert_eq!(restored.state.effects.true_credits, Some(start));
    for _ in 0..10 {
        if restored.state.effects.true_credits.is_none() { break; }
        tick(&mut restored);
    }
    assert_eq!(restored.now_ms - start, 284000);
    assert!(restored.state.effects.true_credits.is_none());
    assert_ne!(restored.state.music.resource.as_deref(), Some(crate::movies::TV_ENDING));
}
