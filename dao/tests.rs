use crate::catalog::RequestRecord;
use crate::dao::*;
use crate::members::{QualificationCounts, WorkerRecord};
use crate::projects::{ProjectProposalRecord, ReasonRecord};
use ink::prelude::{string::String, vec::Vec};

use ink::primitives::Hash;
use scale::Encode;

#[ink::test]
fn ordinary_catalog_growth_keeps_header_fixed_and_index_complete() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let mut data = Dao::new(
        accounts.alice,
        accounts.alice,
        CatalogSeed {
            roles: ink::prelude::vec![CatalogEntry {
                id: 1,
                fixed: true,
                content: CatalogReferenceV1::Seed([1; 32])
            }],
            skills: Vec::new(),
            skill_roles: Vec::new(),
        },
    )
    .unwrap();
    data.projects.project_code = Some(ink::primitives::Hash::from([2; 32]));
    let mut before = Vec::new();
    ink::storage::traits::Storable::encode(&data, &mut before);
    for id in 2..5002 {
        data.upsert_catalog_entry(
            CatalogKind::Role,
            id,
            MetadataCommitmentV1 {
                operation_id: [3; 16],
                hash: [4; 32],
            },
        )
        .unwrap();
    }
    let mut after = Vec::new();
    ink::storage::traits::Storable::encode(&data, &mut after);
    assert_eq!(before, after);
    assert!(after.len() <= 256);
    let ids = crate::indices::values(&data.catalog.role_ids);
    assert_eq!(ids, (1..5002).collect::<Vec<_>>());
    assert!(ids.encode().len() > 16 * 1024);
    data.delete_catalog_entry(CatalogKind::Role, 2500).unwrap();
    data.upsert_catalog_entry(
        CatalogKind::Role,
        5001,
        MetadataCommitmentV1 {
            operation_id: [5; 16],
            hash: [6; 32],
        },
    )
    .unwrap();
    let ids = crate::indices::values(&data.catalog.role_ids);
    assert_eq!(ids.len(), 5000);
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(!ids.contains(&2500));
    assert!(!data.catalog.roles.contains(2500));
    data.upsert_catalog_entry(
        CatalogKind::Role,
        2500,
        MetadataCommitmentV1 {
            operation_id: [7; 16],
            hash: [8; 32],
        },
    )
    .unwrap();
    assert_eq!(
        crate::indices::values(&data.catalog.role_ids),
        (1..5002).collect::<Vec<_>>()
    );
    println!(
        "Dao header={} bytes; 5001 ID values={} bytes across individual storage entries",
        after.len(),
        5001 * 4
    );
}

#[ink::test]
fn fixed_records_have_headroom_below_the_unchanged_storage_entry_limit() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let commitment = MetadataCommitmentV1 {
        operation_id: [1; 16],
        hash: [2; 32],
    };
    let worker = WorkerRecord {
        content: MetadataReferenceV1::Creation(commitment.clone()),
        qualifications: QualificationCounts {
            roles: u32::MAX,
            skills: u32::MAX,
        },
        mode: WorkerMode::Coordinator,
        coordinator_eligible: true,
        calendar_id: [3; 16],
        worker_score: ReputationView {
            weighted_score_sum: u128::MAX,
            rated_minutes: u64::MAX,
        },
        coordinator_score: ReputationView {
            weighted_score_sum: u128::MAX,
            rated_minutes: u64::MAX,
        },
    };
    let request = RequestRecord {
        request_id: [1; 16],
        requester: accounts.alice,
        content: CatalogReferenceV1::Write(commitment.clone()),
        roles: u32::MAX,
        status: SkillRequestStatus::Approved,
        skill_id: Some(u32::MAX),
    };
    let reason: ReasonRecord = (
        [1; 16],
        Some([2; 16]),
        accounts.alice,
        MetadataReferenceV1::Creation(commitment),
        u64::MAX,
        u8::MAX,
    );
    assert_eq!(worker.encode().len(), 123);
    assert_eq!(request.encode().len(), 107);
    assert_eq!(reason.encode().len(), 123);
    assert_eq!(
        ProjectProposalRecord {
            id: [1; 16],
            milestones: u32::MAX
        }
        .encode()
        .len(),
        20
    );
}

fn fresh() -> Dao {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let mut data = Dao::new(
        accounts.alice,
        accounts.alice,
        CatalogSeed {
            roles: ink::prelude::vec![CatalogEntry {
                id: 1,
                fixed: true,
                content: CatalogReferenceV1::Seed([0; 32])
            }],
            skills: Vec::new(),
            skill_roles: Vec::new(),
        },
    )
    .unwrap();
    data.projects.project_code = Some(Hash::from([2; 32]));
    data.bank.configure(false).unwrap();
    data
}
#[ink::test]
fn catalog_rename_retains_origin_and_recreation_selects_new_origin() {
    let mut data = fresh();
    let first = MetadataCommitmentV1 {
        operation_id: [3; 16],
        hash: [4; 32],
    };
    let renamed = MetadataCommitmentV1 {
        operation_id: [5; 16],
        hash: [6; 32],
    };
    data.upsert_catalog_entry(CatalogKind::Skill, 42, first.clone())
        .unwrap();
    data.upsert_catalog_entry(CatalogKind::Skill, 42, renamed.clone())
        .unwrap();
    assert_eq!(
        data.catalog.skills.get(42).unwrap().content,
        CatalogReferenceV1::Write(renamed.clone())
    );
    assert_eq!(
        data.catalog.origins.get(42),
        Some(CatalogReferenceV1::Write(first))
    );
    assert_eq!(
        data.upsert_catalog_entry(CatalogKind::Role, 1, renamed.clone()),
        Err(String::from("fixed_coordinator_role"))
    );
    data.delete_catalog_entry(CatalogKind::Skill, 42).unwrap();
    data.upsert_catalog_entry(CatalogKind::Skill, 42, renamed.clone())
        .unwrap();
    assert_eq!(
        data.catalog.origins.get(42),
        Some(CatalogReferenceV1::Write(renamed))
    );
}

#[test]
fn a_read_cache_reads_each_key_once_and_keeps_what_is_written_to_it() {
    let mut cache = crate::read_cache::ReadCache::<u32, u32>::default();
    assert_eq!(cache.get(&9), None);
    let mut reads = 0;
    for _ in 0..3 {
        let value = cache.get_or_insert_with(9, || {
            reads += 1;
            5
        });
        assert_eq!(*value, 5);
    }
    assert_eq!(reads, 1);
    *cache.get_or_insert_with(3, || 2) = 4;
    assert_eq!(cache.get(&3), Some(&4));
    // A read that fails leaves nothing behind.
    assert_eq!(
        cache.get_or_try_insert_with(7, || Err::<u32, _>("unread")),
        Err("unread")
    );
    assert_eq!(cache.get(&7), None);
    assert_eq!(
        cache.get_or_try_insert_with(7, || Ok::<_, &str>(1)),
        Ok(&mut 1)
    );
    assert_eq!(
        cache.into_iter().collect::<Vec<_>>(),
        ink::prelude::vec![(3, 4), (7, 1), (9, 5)]
    );
}

/// What `run` returns, with the number of storage reads and writes it makes.
pub(crate) fn storage_ops<T>(run: impl FnOnce() -> T) -> (T, usize, usize) {
    let count = || {
        ink::env::test::get_contract_storage_rw::<ink::env::DefaultEnvironment>(
            &ink::env::test::callee::<ink::env::DefaultEnvironment>(),
        )
    };
    let before = count();
    let result = run();
    let after = count();
    (result, after.0 - before.0, after.1 - before.1)
}

#[ink::test]
fn a_public_id_is_taken_once_and_a_claim_is_one_access() {
    let mut data = fresh();
    assert_eq!(
        storage_ops(|| data.ids.claim([1; 16], "invalid_worker_state")),
        (Ok(()), 0, 1)
    );
    // Whatever claims a taken ID is refused, with its own error.
    for code in [
        "invalid_worker_state",
        "invalid_project_state",
        "invalid_dispute_id",
    ] {
        assert_eq!(
            storage_ops(|| data.ids.claim([1; 16], code)),
            (Err(String::from(code)), 0, 1)
        );
    }
    assert!(data.ids.contains([1; 16]));
    assert!(!data.ids.contains([2; 16]));
}

#[ink::test]
fn replacing_ids_frees_dropped_ones_and_refuses_taken_or_repeated_ones() {
    let mut data = fresh();
    let claim = |id: u8, error_if_taken| crate::registry::Claim {
        id: [id; 16],
        error_if_taken,
    };
    let held = [
        claim(1, "duplicate_entity"),
        claim(2, "invalid_storage_state"),
    ];
    data.ids.replace(&[], &held).unwrap();
    data.ids.claim([9; 16], "invalid_deposit_state").unwrap();
    // Keeping an ID is not a collision with itself, and costs nothing: this
    // frees one ID and takes one.
    let next = [
        claim(2, "invalid_storage_state"),
        claim(3, "invalid_storage_state"),
    ];
    assert_eq!(
        storage_ops(|| data.ids.replace(&held, &next)),
        (Ok(()), 0, 2)
    );
    assert!(!data.ids.contains([1; 16]));
    assert!(data.ids.contains([2; 16]));
    assert!(data.ids.contains([3; 16]));
    // A dropped ID can be taken again, by anything.
    data.ids.claim([1; 16], "invalid_submission_state").unwrap();
    // A repeated ID is refused before anything is written.
    assert_eq!(
        storage_ops(|| data.ids.replace(
            &next,
            &[
                claim(4, "duplicate_entity"),
                claim(4, "invalid_storage_state")
            ]
        )),
        (Err(String::from("invalid_storage_state")), 0, 0)
    );
    assert_eq!(
        data.ids.replace(&next, &[claim(9, "duplicate_entity")]),
        Err(String::from("duplicate_entity"))
    );
}

#[ink::test]
fn project_identities_are_rewritten_by_difference() {
    let mut data = fresh();
    let project = [7; 16];
    let first: ProjectIdentities = ink::prelude::vec![
        (
            [1; 16],
            ink::prelude::vec![([2; 16], [3; 16]), ([4; 16], [5; 16])]
        ),
        ([6; 16], ink::prelude::vec![([8; 16], [9; 16])]),
    ];
    data.write_identities(project, &Vec::new(), &first);
    assert_eq!(data.project_identities(project), first);
    // Fewer milestones, another proposal in the second place, then a third.
    let second: ProjectIdentities = ink::prelude::vec![
        ([1; 16], ink::prelude::vec![([4; 16], [5; 16])]),
        (
            [10; 16],
            ink::prelude::vec![([8; 16], [9; 16]), ([11; 16], [12; 16])]
        ),
        ([13; 16], Vec::new()),
    ];
    // Written: the first proposal's record and milestone, the second
    // proposal's record and new milestone, the third proposal's record and the
    // count. Removed: the first proposal's second milestone. A full rewrite
    // would also write the milestone that did not change.
    assert_eq!(
        storage_ops(|| data.write_identities(project, &first, &second)),
        ((), 0, 7)
    );
    assert_eq!(data.project_identities(project), second);
    assert_eq!(
        storage_ops(|| data.write_identities(project, &second, &second)),
        ((), 0, 0)
    );
    assert!(!data.projects.project_milestones.contains((project, 0, 1)));
    // Shrinking removes every entry past the end, and their milestones.
    let third: ProjectIdentities = ink::prelude::vec![([1; 16], Vec::new())];
    assert_eq!(
        storage_ops(|| data.write_identities(project, &second, &third)),
        ((), 0, 7)
    );
    assert_eq!(data.project_identities(project), third);
    assert!(!data.projects.project_milestones.contains((project, 0, 0)));
    assert!(!data.projects.project_proposals.contains((project, 1)));
    assert!(!data.projects.project_milestones.contains((project, 1, 0)));
    assert!(!data.projects.project_milestones.contains((project, 1, 1)));
    assert!(!data.projects.project_proposals.contains((project, 2)));
    data.write_identities(project, &third, &Vec::new());
    assert!(data.project_identities(project).is_empty());
    assert!(!data.projects.project_proposals.contains((project, 0)));
}

#[ink::test]
fn a_project_appends_its_submissions_at_a_fixed_cost() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let mut data = fresh();
    let project = [7; 16];
    data.projects
        .registered_projects
        .insert(accounts.alice, &project);
    // The third costs what the first does: the caller and the count are read,
    // the ID, the entry and the count are written.
    for id in [[1; 16], [2; 16], [3; 16]] {
        assert_eq!(storage_ops(|| data.record_submission(id)), (Ok(()), 2, 3));
    }
    assert_eq!(data.projects.project_submissions.get(project), Some(3));
    for (position, id) in [(0, [1; 16]), (1, [2; 16]), (2, [3; 16])] {
        assert_eq!(
            data.projects
                .project_submission_values
                .get((project, position)),
            Some(id)
        );
    }
    assert_eq!(
        data.record_submission([2; 16]),
        Err(String::from("invalid_submission_state"))
    );
}

#[ink::test]
fn grouped_project_hooks_refuse_a_caller_that_is_not_a_registered_project() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    // The caller is the operator and both fixture controllers, and the Project
    // code is set: only a registered Project may use the hooks now.
    let mut data = fresh();
    let week = crate::calendar::Week::new(2026, 1).unwrap();
    let window: crate::calendar::WeekWindow =
        scale::Decode::decode(&mut &(week, week).encode()[..]).unwrap();
    assert_eq!(
        data.settle_milestone(
            ink::prelude::vec![SettlementVote {
                account: accounts.bob,
                mode: WorkerMode::Worker,
                stars: 5,
                client_stars: None,
                minutes: 60,
            }],
            ink::prelude::vec![(accounts.bob, 100)],
        ),
        Err(String::from("registered_project_required"))
    );
    assert_eq!(
        data.fund_and_assign_team(
            accounts.bob,
            100,
            accounts.charlie,
            ink::prelude::vec![crate::matching::Milestone {
                id: [2; 16],
                window,
                coordinator_minutes: 0,
                requirements: Vec::new(),
            }],
            [0; 32],
        ),
        Err(String::from("registered_project_required"))
    );
    assert_eq!(
        data.record_proposal(ink::prelude::vec![([3; 16], Vec::new())], [3; 16], None),
        Err(String::from("registered_project_required"))
    );
    assert_eq!(
        data.allocate_task(Vec::new()),
        Err(String::from("reservation_controller_required"))
    );
    assert_eq!(
        data.allocate_task(ink::prelude::vec![accounts.bob]),
        Err(String::from("unknown_task_assignee"))
    );
    assert_eq!(data.projects.next_task_id, 1);
    assert_eq!(
        data.record_submission([4; 16]),
        Err(String::from("registered_project_required"))
    );
    assert!(!data.ids.contains([3; 16]));
    assert!(!data.ids.contains([4; 16]));
    assert_eq!(data.bank.balance(accounts.bob), 0);
}

/// Kreivo's asset extension for accounting tests: every account holds
/// nothing, and a deposit or transfer moves what it is asked to.
struct Assets;
impl ink::env::test::ChainExtension for Assets {
    fn ext_id(&self) -> u16 {
        0
    }
    fn call(&mut self, func_id: u16, input: &[u8], output: &mut Vec<u8>) -> u32 {
        let input = <Vec<u8> as scale::Decode>::decode(&mut &input[..]).unwrap();
        let moved = match func_id {
            0 => 0,
            _ => {
                <(u8, u32, u128) as scale::Decode>::decode(&mut &input[..])
                    .unwrap()
                    .2
            }
        };
        scale::Encode::encode_to(&moved, output);
        0
    }
}

/// Register `account` as a worker with `skills` and 600 minutes a week
/// besides `overrides`. Leaves `account` as the caller.
fn register(
    data: &mut Dao,
    account: ink::primitives::AccountId,
    calendar: u8,
    skills: &[u32],
    overrides: Vec<crate::calendar::WeekOverride>,
) {
    ink::env::test::set_caller::<ink::env::DefaultEnvironment>(account);
    data.register_worker(
        RegisterWorkerCoreRequest {
            content: MetadataCommitmentV1 {
                operation_id: [calendar; 16],
                hash: [calendar; 32],
            },
            qualifications: Qualifications {
                role_ids: ink::prelude::vec![1],
                skill_ids: skills.to_vec(),
            },
            calendar: crate::calendar::CalendarDefinition {
                default_weekly_minutes: 600,
                overrides,
            },
        },
        [calendar; 16],
    )
    .unwrap();
}

/// A Dao with skill 7 in its catalog, whose caller, Alice, is the operator
/// and the registered Project `[7; 16]`.
fn with_project() -> Dao {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    ink::env::test::register_chain_extension(Assets);
    let mut data = fresh();
    data.upsert_catalog_entry(
        CatalogKind::Skill,
        7,
        MetadataCommitmentV1 {
            operation_id: [3; 16],
            hash: [4; 32],
        },
    )
    .unwrap();
    data.projects
        .registered_projects
        .insert(accounts.alice, &[7; 16]);
    data
}

fn score(hundredths: u128, minutes: u64) -> ReputationView {
    ReputationView {
        weighted_score_sum: hundredths * u128::from(minutes),
        rated_minutes: minutes,
    }
}

#[ink::test]
fn settle_milestone_applies_each_vote_then_each_credit() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let mut data = with_project();
    register(&mut data, accounts.bob, 11, &[7], Vec::new());
    register(&mut data, accounts.charlie, 12, &[7], Vec::new());
    ink::env::test::set_caller::<ink::env::DefaultEnvironment>(accounts.alice);
    let vote = |account, mode, stars, client_stars, minutes| SettlementVote {
        account,
        mode,
        stars,
        client_stars,
        minutes,
    };
    data.settle_milestone(
        ink::prelude::vec![
            // The default policy blends the coordinator's 4 and the
            // client's 2 half and half: 3.00 over 60 minutes.
            vote(accounts.bob, WorkerMode::Worker, 4, Some(2), 60),
            // Alone, 5 stars count as 5.00.
            vote(accounts.charlie, WorkerMode::Coordinator, 5, None, 30),
            vote(accounts.bob, WorkerMode::Worker, 5, None, 60),
        ],
        ink::prelude::vec![
            (accounts.bob, 70),
            (accounts.charlie, 30),
            (accounts.bob, 5)
        ],
    )
    .unwrap();
    let worker = |data: &Dao, account| data.members.workers.get(account).unwrap();
    assert_eq!(worker(&data, accounts.bob).worker_score, score(400, 120));
    assert_eq!(
        worker(&data, accounts.bob).coordinator_score,
        crate::reputation::empty()
    );
    assert_eq!(
        worker(&data, accounts.charlie).coordinator_score,
        score(500, 30)
    );
    assert_eq!(
        worker(&data, accounts.charlie).worker_score,
        crate::reputation::empty()
    );
    assert_eq!(data.bank.balance(accounts.bob), 75);
    assert_eq!(data.bank.balance(accounts.charlie), 30);
    // A vote outside one to five stars fails the settlement.
    assert_eq!(
        data.settle_milestone(
            ink::prelude::vec![vote(accounts.bob, WorkerMode::Worker, 6, None, 60)],
            Vec::new()
        ),
        Err(String::from("invalid_contract"))
    );
    assert_eq!(
        data.settle_milestone(
            ink::prelude::vec![vote(accounts.bob, WorkerMode::Worker, 4, Some(0), 60)],
            Vec::new()
        ),
        Err(String::from("invalid_contract"))
    );
}

#[ink::test]
fn fund_and_assign_team_debits_the_client_and_reserves_the_calling_projects_team() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let mut data = with_project();
    let first = crate::calendar::Week::new(2026, 1).unwrap();
    let second = crate::calendar::Week::new(2026, 2).unwrap();
    let window = |week: crate::calendar::Week| -> crate::calendar::WeekWindow {
        scale::Decode::decode(&mut &(week, week).encode()[..]).unwrap()
    };
    register(&mut data, accounts.bob, 11, &[7], Vec::new());
    register(&mut data, accounts.charlie, 12, &[7], Vec::new());
    // Frank has the best score and no time in the first week.
    register(
        &mut data,
        accounts.frank,
        13,
        &[7],
        ink::prelude::vec![crate::calendar::WeekOverride {
            week: first,
            capacity: 0,
        }],
    );
    register(&mut data, accounts.django, 14, &[], Vec::new());
    for (account, rated) in [
        (accounts.bob, score(400, 60)),
        (accounts.frank, score(500, 60)),
    ] {
        let mut worker = data.members.workers.get(account).unwrap();
        worker.worker_score = rated;
        data.members.workers.insert(account, &worker);
    }
    data.bank.credit(accounts.eve, 500).unwrap();
    ink::env::test::set_caller::<ink::env::DefaultEnvironment>(accounts.alice);
    let requirement = |key, minutes| crate::matching::Requirement {
        key,
        role_id: 1,
        skill_ids: ink::prelude::vec![7],
        minutes,
    };
    let milestones = || {
        ink::prelude::vec![
            crate::matching::Milestone {
                id: [2; 16],
                window: window(first),
                coordinator_minutes: 60,
                requirements: ink::prelude::vec![requirement(1, 120), requirement(2, 90)],
            },
            crate::matching::Milestone {
                id: [3; 16],
                window: window(second),
                coordinator_minutes: 30,
                requirements: ink::prelude::vec![requirement(1, 45)],
            },
        ]
    };
    // The debit comes first, and writes nothing when the balance is short.
    assert_eq!(
        storage_ops(|| data.fund_and_assign_team(
            accounts.eve,
            501,
            accounts.django,
            milestones(),
            [0; 32]
        ))
        .0,
        Err(String::from("insufficient_balance"))
    );
    assert!(data
        .calendar(accounts.django)
        .unwrap()
        .reservations
        .is_empty());
    // First week: Bob outranks Charlie, and a worker fills one slot of a
    // milestone. Second week: Frank outranks both, and a worker of an
    // earlier milestone is preferred to him. No choice here is a tie, so
    // the seed draws nothing.
    assert_eq!(
        data.fund_and_assign_team(accounts.eve, 200, accounts.django, milestones(), [0; 32]),
        Ok(ink::prelude::vec![
            ink::prelude::vec![(1, accounts.bob), (2, accounts.charlie)],
            ink::prelude::vec![(1, accounts.bob)],
        ])
    );
    assert_eq!(data.bank.balance(accounts.eve), 300);
    let reserved = |data: &Dao, account| -> Vec<_> {
        data.calendar(account)
            .unwrap()
            .reservations
            .into_iter()
            .map(|item| {
                // Reserved for the calling Project, whatever it would claim.
                assert_eq!(item.project_id, [7; 16]);
                (
                    item.milestone_id.unwrap(),
                    item.requirement_key,
                    item.week,
                    item.minutes,
                )
            })
            .collect()
    };
    assert_eq!(
        reserved(&data, accounts.django),
        [([2; 16], None, first, 60), ([3; 16], None, second, 30)]
    );
    assert_eq!(
        reserved(&data, accounts.bob),
        [
            ([2; 16], Some(1), first, 120),
            ([3; 16], Some(1), second, 45)
        ]
    );
    assert_eq!(
        reserved(&data, accounts.charlie),
        [([2; 16], Some(2), first, 90)]
    );
    assert!(reserved(&data, accounts.frank).is_empty());
}

#[ink::test]
fn equal_candidates_are_drawn_from_one_stream_in_account_order() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let mut data = with_project();
    let week = crate::calendar::Week::new(2026, 1).unwrap();
    let window: crate::calendar::WeekWindow =
        scale::Decode::decode(&mut &(week, week).encode()[..]).unwrap();
    // Registered out of account order: the draw is over accounts in order.
    for (account, calendar) in [
        (accounts.frank, 13),
        (accounts.bob, 11),
        (accounts.charlie, 12),
    ] {
        register(&mut data, account, calendar, &[7], Vec::new());
    }
    register(&mut data, accounts.django, 14, &[], Vec::new());
    ink::env::test::set_caller::<ink::env::DefaultEnvironment>(accounts.alice);
    let team = |data: &mut Dao, seed: u8| -> Vec<_> {
        let requirement = |key| crate::matching::Requirement {
            key,
            role_id: 1,
            skill_ids: ink::prelude::vec![7],
            minutes: 10,
        };
        let teams = data
            .fund_and_assign_team(
                accounts.eve,
                0,
                accounts.django,
                ink::prelude::vec![crate::matching::Milestone {
                    id: [seed; 16],
                    window,
                    coordinator_minutes: 0,
                    requirements: ink::prelude::vec![requirement(1), requirement(2)],
                }],
                [seed; 32],
            )
            .unwrap();
        teams[0].iter().map(|(_, account)| *account).collect()
    };
    // Recorded from this implementation. A change of the order candidates
    // are listed in, or of how many draws a choice takes, changes these; that
    // the stream matches the reference is for the backend's provider tests,
    // which run the built contract.
    let (bob, charlie, frank) = (accounts.bob, accounts.charlie, accounts.frank);
    for (seed, expected) in [
        (0, [charlie, bob]),
        (1, [frank, bob]),
        (2, [bob, frank]),
        (3, [charlie, frank]),
        (4, [bob, frank]),
        (5, [charlie, frank]),
    ] {
        assert_eq!(team(&mut data, seed), expected, "seed {seed}");
    }
}

#[ink::test]
fn record_proposal_records_identities_and_qualifications_and_answers_the_percent() {
    let mut data = with_project();
    let project = [7; 16];
    let identities: ProjectIdentities =
        ink::prelude::vec![([1; 16], ink::prelude::vec![([2; 16], [3; 16])])];
    let references = |skill| Qualifications {
        role_ids: ink::prelude::vec![1],
        skill_ids: ink::prelude::vec![skill],
    };
    // The catalog is asked before anything is recorded for the proposal.
    assert_eq!(
        data.record_proposal(Vec::new(), [1; 16], Some(references(8))),
        Err(String::from("unknown_qualification"))
    );
    assert_eq!(data.proposal_qualifications([1; 16]), None);
    assert_eq!(
        data.record_proposal(identities.clone(), [1; 16], Some(references(7))),
        Ok(data.compensation_policy())
    );
    assert_eq!(data.project_identities(project), identities);
    assert_eq!(data.proposal_qualifications([1; 16]), Some(references(7)));
    assert_eq!(
        crate::indices::values(&data.projects.proposal_ids),
        [[1; 16]]
    );
    for id in [[1; 16], [2; 16], [3; 16]] {
        assert!(data.ids.contains(id));
    }
    // Another milestone takes an ID something else holds.
    data.ids.claim([9; 16], "invalid_deposit_state").unwrap();
    let mut taken = identities.clone();
    taken[0].1.push(([4; 16], [9; 16]));
    assert_eq!(
        data.record_proposal(taken, [1; 16], Some(references(7))),
        Err(String::from("invalid_storage_state"))
    );
    // Deleting the proposal frees its IDs and forgets its references.
    assert_eq!(
        data.record_proposal(Vec::new(), [1; 16], None),
        Ok(data.compensation_policy())
    );
    assert!(data.project_identities(project).is_empty());
    assert_eq!(data.proposal_qualifications([1; 16]), None);
    assert!(crate::indices::values(&data.projects.proposal_ids).is_empty());
    for id in [[1; 16], [2; 16], [3; 16]] {
        assert!(!data.ids.contains(id));
    }
}

#[ink::test]
fn coordinators_are_indexed_by_their_mode_and_chosen_from_that_index() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let mut data = fresh();
    // Factory setup closes the fixture path: register a caller as a Project.
    data.projects.project_code = None;
    let week = crate::calendar::Week::new(2026, 1).unwrap();
    for (account, calendar) in [
        (accounts.bob, 11),
        (accounts.charlie, 12),
        (accounts.django, 13),
    ] {
        register(&mut data, account, calendar, &[], Vec::new());
    }
    let coordinators = |data: &Dao| crate::indices::values(&data.members.coordinators);
    let select = |data: &Dao| {
        ink::env::test::set_caller::<ink::env::DefaultEnvironment>(accounts.alice);
        data.select_coordinator(accounts.eve, week, [7; 32])
            .map(|(account, _)| account)
    };
    assert!(coordinators(&data).is_empty());
    assert_eq!(select(&data), Err(String::from("no_available_candidate")));
    // Eligibility alone does not make a coordinator: the member chooses the mode.
    ink::env::test::set_caller::<ink::env::DefaultEnvironment>(accounts.alice);
    data.promote_coordinator(accounts.django).unwrap();
    data.promote_coordinator(accounts.bob).unwrap();
    assert!(coordinators(&data).is_empty());
    ink::env::test::set_caller::<ink::env::DefaultEnvironment>(accounts.charlie);
    assert_eq!(
        data.set_worker_mode(WorkerMode::Coordinator),
        Err(String::from("coordinator_not_eligible"))
    );
    for account in [accounts.django, accounts.bob] {
        ink::env::test::set_caller::<ink::env::DefaultEnvironment>(account);
        data.set_worker_mode(WorkerMode::Coordinator).unwrap();
        // Asking again changes nothing.
        data.set_worker_mode(WorkerMode::Coordinator).unwrap();
    }
    let mut expected = ink::prelude::vec![accounts.bob, accounts.django];
    expected.sort();
    assert_eq!(coordinators(&data), expected);
    // Neither is rated, so the seed draws between them, in account order.
    // The outcome is recorded from this implementation, like the teams in
    // `equal_candidates_are_drawn_from_one_stream_in_account_order`.
    let chosen = select(&data).unwrap();
    assert_eq!(chosen, accounts.bob);
    ink::env::test::set_caller::<ink::env::DefaultEnvironment>(chosen);
    data.set_worker_mode(WorkerMode::Worker).unwrap();
    data.set_worker_mode(WorkerMode::Worker).unwrap();
    expected.retain(|account| *account != chosen);
    assert_eq!(coordinators(&data), expected);
    assert_eq!(select(&data), Ok(expected[0]));
    // The client is never its own coordinator.
    ink::env::test::set_caller::<ink::env::DefaultEnvironment>(accounts.alice);
    assert_eq!(
        data.select_coordinator(expected[0], week, [7; 32]),
        Err(String::from("no_available_candidate"))
    );
}

#[ink::test]
fn the_operator_sets_governance_once_and_governance_decides_after() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let set_caller = ink::env::test::set_caller::<ink::env::DefaultEnvironment>;
    let mut data = with_project();
    // Alice is the operator.
    assert_eq!(data.dispute_resolver(), accounts.alice);
    set_caller(accounts.bob);
    assert_eq!(
        data.set_governance(accounts.bob),
        Err(String::from("system_origin_required"))
    );
    set_caller(accounts.alice);
    let own = ink::env::account_id::<ink::env::DefaultEnvironment>();
    for unusable in [ink::primitives::AccountId::from([0; 32]), own] {
        assert_eq!(
            data.set_governance(unusable),
            Err(String::from("invalid_contract"))
        );
    }
    data.set_governance(accounts.charlie).unwrap();
    assert_eq!(data.dispute_resolver(), accounts.charlie);
    assert_eq!(
        data.set_governance(accounts.alice),
        Err(String::from("system_origin_required"))
    );
    set_caller(accounts.charlie);
    data.set_governance(accounts.django).unwrap();
    assert_eq!(data.dispute_resolver(), accounts.django);
}

#[ink::test]
fn a_coordinator_settles_an_answered_dispute_while_the_dao_has_no_governance() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let set_caller = ink::env::test::set_caller::<ink::env::DefaultEnvironment>;
    let mut data = with_project();
    data.projects.project_code = None;
    register(&mut data, accounts.django, 13, &[], Vec::new());
    register(&mut data, accounts.frank, 14, &[], Vec::new());
    // Alice is both the operator and the registered Project.
    let settle = |data: &mut Dao, decider, answered| {
        set_caller(accounts.alice);
        data.settle_dispute(decider, answered, ink::prelude::vec![(accounts.bob, 1)])
    };
    // A worker, even an eligible one, decides only in coordinator mode.
    set_caller(accounts.alice);
    data.promote_coordinator(accounts.django).unwrap();
    for decider in [accounts.django, accounts.frank] {
        assert_eq!(
            settle(&mut data, decider, true),
            Err(String::from("dispute_resolver_required"))
        );
    }
    set_caller(accounts.django);
    data.set_worker_mode(WorkerMode::Coordinator).unwrap();
    // Not before the other party answered or had its time to.
    assert_eq!(
        settle(&mut data, accounts.django, false),
        Err(String::from("dispute_answer_pending"))
    );
    settle(&mut data, accounts.django, true).unwrap();
    assert_eq!(data.bank.balance(accounts.bob), 1);
    // The operator decides without waiting.
    settle(&mut data, accounts.alice, false).unwrap();
    // Back in worker mode, it no longer decides.
    set_caller(accounts.django);
    data.set_worker_mode(WorkerMode::Worker).unwrap();
    assert_eq!(
        settle(&mut data, accounts.django, true),
        Err(String::from("dispute_resolver_required"))
    );
    // Under governance, only governance decides.
    set_caller(accounts.django);
    data.set_worker_mode(WorkerMode::Coordinator).unwrap();
    set_caller(accounts.alice);
    data.set_governance(accounts.charlie).unwrap();
    assert_eq!(
        settle(&mut data, accounts.django, true),
        Err(String::from("dispute_resolver_required"))
    );
    settle(&mut data, accounts.charlie, false).unwrap();
}

#[ink::test]
fn settle_dispute_credits_only_for_a_registered_project_and_the_resolver() {
    let accounts = ink::env::test::default_accounts::<ink::env::DefaultEnvironment>();
    let set_caller = ink::env::test::set_caller::<ink::env::DefaultEnvironment>;
    let mut data = with_project();
    data.set_governance(accounts.charlie).unwrap();
    // Alice is the registered Project; the operator no longer decides.
    assert_eq!(
        data.settle_dispute(accounts.alice, true, ink::prelude::vec![(accounts.bob, 7)]),
        Err(String::from("dispute_resolver_required"))
    );
    data.settle_dispute(
        accounts.charlie,
        true,
        ink::prelude::vec![(accounts.bob, 7), (accounts.eve, 3)],
    )
    .unwrap();
    assert_eq!(data.bank.balance(accounts.bob), 7);
    assert_eq!(data.bank.balance(accounts.eve), 3);
    set_caller(accounts.bob);
    assert_eq!(
        data.settle_dispute(
            accounts.charlie,
            true,
            ink::prelude::vec![(accounts.bob, 7)]
        ),
        Err(String::from("registered_project_required"))
    );
    assert_eq!(data.bank.balance(accounts.bob), 7);
}
