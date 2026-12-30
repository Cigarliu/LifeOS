"""Build and exercise the real Rig adapter without changing LifeOS or its lock."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
RIG = ROOT / "qa" / "rig"
DEPENDENCIES = """futures = "0.3"
rig-reqwest = {version="=0.47.2",default-features=false,features=["native-tls"]}
rig-core = {version="=0.47.2",default-features=false,features=["reqwest","native-tls"]}
rig-agent = {version="=0.47.2",default-features=false}
"""
CHECKS = [
    "ask::tests::watch_draft_is_optional_and_only_a_native_tool_can_supply_it",
    "ask::tests::watch_draft_strictly_rejects_commands_invalid_args_and_stale_calls",
    "ask::tests::cursor_coverage_distinguishes_time_screen_and_returned_intervals",
    "ask::tests::missing_or_out_of_scope_cursor_never_moves_to_a_different_screen",
    "ask::tests::same_process_different_product_invalidates_text_sample_and_visual_ids",
    "ask::tests::activity_hints_are_scoped_and_citations_require_a_new_read",
    "ask::tests::activity_paging_and_uncited_turn_expire_after_erasure",
    "ask::field::field_protocol_replays_granted_context_and_never_reads_user_data",
    "ask::tests::prior_pairs_use_native_roles_only_inside_the_same_grant",
    "ask::tests::reopening_a_saved_thread_replays_ordered_roles_and_rechecks_the_destination",
    "ask::tests::local_compaction_keeps_latest_and_does_not_call_a_summary_model",
    "ask::tests::follow_up_can_reject_a_false_lead_discover_an_alias_and_cite_fresh_evidence",
    "ask::tests::empty_tool_result_does_not_override_answer",
    "ask::tests::bad_scope_cancellation_and_consent_are_fail_closed",
    "ask::tests::follow_up_must_refresh_a_scoped_hint_before_requesting_a_local_seek",
    "ask::tests::yoagent_accepts_plain_answers_with_or_without_tools_and_without_an_archive",
    "ask::tests::yoagent_may_choose_different_actions_for_identical_input",
    "ask::tests::runtime_capability_gates_precede_consent_and_provider_dispatch",
    "ask::tests::replacing_runtime_keeps_grants_context_and_citations_in_host",
    "ask::tests::host_contract_runs_without_an_agent_and_denies_ungranted_operations",
    "ask::tests::cursor_foreground_survives_ocr_miss_and_a_sample_ending_too_early",
    "ask::tests::foreground_summary_clips_runs_without_filling_pauses_or_gaps",
    "ask::tests::cursor_context_requires_tools_a_live_point_and_an_unchanged_frame",
    "ask::tests::foreground_metadata_is_untrusted_and_does_not_cross_a_tool_revocation",
    "ask::tests::citations_recheck_recording_interruptions_after_a_text_hit",
    "ask::tests::app_scan_has_a_bounded_cursor_and_never_mints_a_source",
    "ask::tests::visual_record_checks_interruptions_and_scope_clock",
    "ask::tests::foreground_bindings_expire_uncited_answers_on_either_screen",
    "ask::tests::foreground_consent_never_rebinds_a_missing_or_replaced_screen",
    "ask::tests::app_browse_bounds_the_same_work_for_unknown_and_out_of_scope_labels",
    "ask::tests::app_browse_resumes_tied_screen_times_without_repeating_a_clipped_frame",
    "ask::tests::damaged_ocr_preserves_the_app_but_never_reuses_stale_text_or_crosses_a_break",
]
YOAGENT_CHECKS = [
    "ask::tests::live_followups_get_separate_drafts_without_replaying_them_from_chat",
    "ask::tests::visual_tools_follow_profile_and_attachment_without_keyword_routing",
    "ask::tests::ask_visual_rejection_is_scoped_and_continues_text_without_reasking",
    "ask::tests::visual_permission_cancel_does_not_start_next_request",
    "ask::tests::live_interventions_use_native_queues_and_survive_hide",
    "ask::tests::queued_question_requires_its_own_image_decision",
    "ask::tests::memory_is_opt_in_filtered_and_only_proposed",
    "ask::tests::soul_stays_user_data_and_cannot_change_the_grant_or_request_shape",
]
ENV_KEYS = ("LIFEOS_BASE_URL", "LIFEOS_MODEL", "LIFEOS_API_KEY")


def replace_once(path, old, new):
    text = path.read_text(encoding="utf-8")
    if text.count(old) != 1:
        raise SystemExit(f"Review the adapter integration point in {path.name}")
    path.write_text(text.replace(old, new), encoding="utf-8")


def overlay(temp, runtime):
    for folder in ("src", "core", "vendor", "model", "qa/samples"):
        shutil.copytree(ROOT / folder, temp / folder)
    for file in ("build.rs", "Cargo.toml", "Cargo.lock"):
        shutil.copy2(ROOT / file, temp / file)
    # Keep the real platform crate in Cargo's locked graph. The isolated
    # workspace does not share a parent directory with the application.
    platform = temp / "win"
    platform.mkdir()
    shutil.copy2(ROOT.parent / "win" / "Cargo.toml", platform / "Cargo.toml")
    shutil.copytree(ROOT.parent / "win" / "src", platform / "src")
    manifest = temp / "Cargo.toml"
    manifest.write_text(manifest.read_text().replace('path="../win"', 'path="win"'))
    ask = temp / "src" / "ask"
    if runtime == "rig":
        shutil.copy2(RIG / "Cargo.lock", temp / "Cargo.lock")
        replace_once(temp / "Cargo.toml", "[dependencies]\n", "[dependencies]\n" + DEPENDENCIES)
        # Remove the original implementation and crate completely. Any host
        # dependency on a framework type will break this build.
        replace_once(temp / "Cargo.toml", 'yoagent = { version = "=0.28.4", default-features = false }\n', "")
        host = temp / "src" / "ask.rs"
        for mod in ("adapter", "yo_context", "yo_pool", "yo_tools", "yo_transport"):
            replace_once(host, f"mod {mod};\n", "")
            (ask / f"{mod}.rs").unlink()
        replace_once(host, '    include!("ask/yo_tests.rs");\n', "")
        (ask / "yo_tests.rs").unlink()
        shutil.copy2(RIG / "runtime.rs", ask / "rig.rs")
        with (temp / "src" / "ask.rs").open("a", encoding="utf-8") as out:
            out.write("\nmod rig;\n")
        replace_once(ask / "runtime.rs", "&super::adapter::YoAgent", "&super::rig::Rig")
    with (ask / "field.rs").open("a", encoding="utf-8") as out:
        out.write("\n" + (RIG / "field.rs").read_text(encoding="utf-8"))


def run(args, tmp):
    # Cargo can reach its registry. No LifeOS config, provider credentials
    # or original desktop profile are needed by the compiler or these tests.
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("LIFEOS_", "OPENAI_", "SYNTHETIC_"))}
    # Do not share test artifacts with the production build. Both packages
    # have the same name and Cargo can otherwise reuse stale test binaries.
    env.update(TMPDIR=str(tmp), CARGO_TARGET_DIR=str(tmp / "target"),
               RUST_MIN_STACK=str(8 << 20))
    overlay(tmp, args.runtime)
    build = subprocess.run(
        ["cargo", "test", "--locked", "--no-run", "--bin", "lifeos",
         "--message-format=json-render-diagnostics"],
        cwd=tmp, env=env, check=True, stdout=subprocess.PIPE, text=True)
    binary, = [msg["executable"] for msg in map(json.loads, build.stdout.splitlines())
               if msg.get("executable") and msg.get("target", {}).get("name") == "lifeos"]
    env = {k: env[k] for k in ("PATH", "TMPDIR", "RUST_MIN_STACK", "LD_LIBRARY_PATH",
                               "SSL_CERT_FILE", "SSL_CERT_DIR") if k in env}
    env["HOME"] = str(tmp)
    tests = subprocess.check_output([binary, "--list"], cwd=tmp, env=env, text=True)
    env["LIFEOS_CONTRACT_RUNTIME"] = args.runtime
    checks = CHECKS + (YOAGENT_CHECKS if args.runtime == "yoagent" else [])
    for name in checks:
        if name + ": test" not in tests:
            raise SystemExit(f"Missing contract case: {name}")
    print(f"Runtime under test: {args.runtime}. Loopback only.", flush=True)
    subprocess.run([binary, "--exact", *checks], cwd=tmp, env=env, check=True)
    if args.external:
        name = "ask::field::external_synthetic_comparison"
        if name + ": test" not in tests:
            raise SystemExit("Missing external test entry")
        out = Path.cwd() / f"LifeOS-{args.runtime}-{args.external}.json"
        # Refuse to overwrite any prior evaluation. Checkpoints stay private.
        with out.open("xb"):
            out.chmod(0o600)
        creds = {key: os.environ[key] for key in ENV_KEYS if key in os.environ}
        env.update(creds, SYNTHETIC_RUN=args.external, RUNTIME_UNDER_TEST=args.runtime,
                   SYNTHETIC_OUTPUT=str(out))
        subprocess.run([binary, "--exact", "--ignored", name], cwd=tmp, env=env, check=True)
        print("Review scores in", out.name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", choices=("rig", "yoagent"), default="rig")
    parser.add_argument("--external", choices=("quick", "evaluate"),
                        help="Sends synthetic tasks to your endpoint. API charges may apply.")
    args = parser.parse_args()
    if sys.platform != "linux":
        parser.error("Use Linux for the isolated runtime proof")
    if args.external and ("CI" in os.environ or
                          not all(os.environ.get(k) for k in ENV_KEYS[:2])):
        parser.error("External evaluation requires an explicit test endpoint and model outside CI")
    with tempfile.TemporaryDirectory(prefix="lifeos-runtime-") as where:
        run(args, Path(where))
