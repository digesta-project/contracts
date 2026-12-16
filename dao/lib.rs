#![cfg_attr(not(feature = "std"), no_std, no_main)]

pub mod assets;
pub mod calendar;
mod catalog;
mod config;
mod factory;
mod indices;
pub mod matching;
mod members;
mod payments;
mod projects;
mod read_cache;
mod registry;
pub mod reputation;
#[cfg(test)]
mod tests;

#[ink::contract]
pub mod dao {
    use crate::assets::{AssetId, PaymentAsset};
    use crate::calendar::{CalendarDefinition, CalendarView, ReservationView, Week, WeekWindow};
    pub(crate) use crate::indices::insert as insert_sorted;
    use crate::{
        matching::Milestone,
        reputation::{Contribution, ScorePolicy},
    };
    use ink::prelude::{collections::BTreeSet, string::String, vec::Vec};
    #[cfg(feature = "std")]
    use ink::storage::traits::StorageLayout;

    pub type Result<T> = core::result::Result<T, String>;
    pub type Id = [u8; 16];
    pub type MilestoneIdentity = (Id, Id);
    pub type ProjectIdentities = Vec<(Id, Vec<MilestoneIdentity>)>;
    /// Each milestone's assignments: requirement key and worker.
    pub type Teams = Vec<Vec<(u32, AccountId)>>;

    /// Fixed-size reference to one immutable adapter-owned creation record.
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct MetadataCommitmentV1 {
        pub operation_id: Id,
        pub hash: [u8; 32],
    }
    /// Historical imports must not fabricate an old signed creation operation.
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    #[allow(
        clippy::cast_possible_truncation,
        reason = "SCALE indexes two fixed reference variants."
    )]
    pub enum MetadataReferenceV1 {
        #[codec(index = 0)]
        Creation(MetadataCommitmentV1),
    }

    /// Names/categories are API-owned; only these fixed references are stored.
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    #[allow(
        clippy::cast_possible_truncation,
        reason = "Three fixed SCALE variants."
    )]
    pub enum CatalogReferenceV1 {
        #[codec(index = 0)]
        Write(MetadataCommitmentV1),
        #[codec(index = 2)]
        Seed([u8; 32]),
    }

    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct Qualifications {
        pub role_ids: Vec<u32>,
        pub skill_ids: Vec<u32>,
    }
    impl Qualifications {
        pub(crate) fn validate(&self) -> Result<()> {
            valid_ids(&self.role_ids)?;
            valid_ids(&self.skill_ids)
        }
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub enum WorkerMode {
        Worker,
        Coordinator,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub enum CatalogKind {
        Role,
        Skill,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub enum SkillRequestStatus {
        Pending,
        Approved,
        Rejected,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub enum SkillRequestDecision {
        Approve,
        Reject,
    }
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct CatalogEntry {
        pub id: u32,
        pub fixed: bool,
        pub content: CatalogReferenceV1,
    }
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct SkillRoleAssociation {
        pub skill_id: u32,
        pub role_ids: Vec<u32>,
        pub origin: CatalogReferenceV1,
    }
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct CatalogSeed {
        pub roles: Vec<CatalogEntry>,
        pub skills: Vec<CatalogEntry>,
        pub skill_roles: Vec<SkillRoleAssociation>,
    }
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct RegisterWorkerCoreRequest {
        pub content: MetadataCommitmentV1,
        pub qualifications: Qualifications,
        pub calendar: CalendarDefinition,
    }
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct SkillRequestView {
        pub request_id: Id,
        pub requester: AccountId,
        pub content: CatalogReferenceV1,
        pub role_ids: Vec<u32>,
        pub status: SkillRequestStatus,
        pub skill_id: Option<u32>,
    }
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct ReputationView {
        pub weighted_score_sum: u128,
        pub rated_minutes: u64,
    }
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct WorkerCore {
        pub account: AccountId,
        pub content: MetadataReferenceV1,
        pub qualifications: Qualifications,
        pub mode: WorkerMode,
        pub coordinator_eligible: bool,
        pub calendar: CalendarView,
        pub worker_score: ReputationView,
        pub coordinator_score: ReputationView,
    }
    /// One rating applied at a milestone's settlement. `stars` alone count as
    /// they are; with `client_stars`, the client's score, the score policy
    /// blends the two.
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct SettlementVote {
        pub account: AccountId,
        pub mode: WorkerMode,
        pub stars: u8,
        pub client_stars: Option<u8>,
        pub minutes: u32,
    }
    #[derive(Debug, Clone, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub(crate) struct Worker {
        pub(crate) content: MetadataReferenceV1,
        pub(crate) qualifications: Qualifications,
        pub(crate) mode: WorkerMode,
        pub(crate) coordinator_eligible: bool,
        pub(crate) calendar_id: Id,
        pub(crate) worker_score: ReputationView,
        pub(crate) coordinator_score: ReputationView,
    }

    /// The kind uses the unchanged v1 DomainEventKind SCALE discriminant. The
    /// provider shell supplies operation/time/cursor and commits the durable event.
    #[derive(Debug, Clone, PartialEq, Eq, scale::Encode, scale::Decode)]
    #[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
    pub struct Effect {
        pub kind: u8,
        pub entity_id: Option<Id>,
        pub recipients: Vec<AccountId>,
        /// Exact private allocation returned only by compact task creation.
        pub allocated_task_id: Option<u32>,
    }
    impl Effect {
        pub(crate) fn new(kind: u8, entity_id: Option<Id>, account: AccountId) -> Self {
            Self {
                kind,
                entity_id,
                recipients: ink::prelude::vec![account],
                allocated_task_id: None,
            }
        }
        pub(crate) fn moderated(kind: u8, id: Id, requester: AccountId, root: AccountId) -> Self {
            Self {
                kind,
                entity_id: Some(id),
                recipients: BTreeSet::from([requester, root]).into_iter().collect(),
                allocated_task_id: None,
            }
        }
    }
    pub(crate) fn require(condition: bool, code: &str) -> Result<()> {
        if condition {
            Ok(())
        } else {
            Err(code.into())
        }
    }
    pub(crate) fn count(value: usize) -> u32 {
        u32::try_from(value).expect("domain list exceeds u32")
    }
    pub(crate) fn valid_ids(ids: &[u32]) -> Result<()> {
        let unique: BTreeSet<_> = ids.iter().collect();
        require(
            !ids.contains(&0) && unique.len() == ids.len(),
            "invalid_contract",
        )
    }
    #[ink(storage)]
    pub struct Dao {
        pub(crate) config: crate::config::Config,
        pub(crate) catalog: crate::catalog::Catalog,
        pub(crate) members: crate::members::Members,
        pub(crate) projects: crate::projects::Projects,
        pub(crate) ids: crate::registry::PublicIds,
        pub(crate) calendars: crate::calendar::Calendars,
    }

    impl Dao {
        // Deployment and operator configuration.

        #[ink(constructor)]
        pub fn new(
            reservation_controller: AccountId,
            reference_controller: AccountId,
            seed: CatalogSeed,
        ) -> Result<Self> {
            let mut result = Self {
                config: crate::config::Config {
                    root: <Self as ink::codegen::StaticEnv>::env().caller(),
                    reservation_controller,
                    reference_controller,
                    score_policy: ScorePolicy::default(),
                    compensation_percent: 10,
                    governance: Default::default(),
                    payment: Default::default(),
                },
                catalog: Default::default(),
                members: Default::default(),
                projects: crate::projects::Projects::new(),
                ids: Default::default(),
                calendars: Default::default(),
            };
            result.seed_catalog(seed)?;
            Ok(result)
        }

        /// Operator-only, one-time Project code selection; closes fixture-controller access.
        #[ink(message)]
        pub fn configure_project_code(&mut self, code: Hash) -> Result<()> {
            crate::projects::configure_project_code(self, code)
        }

        /// Operator-only, at any time: pay Projects approved from now on in
        /// `asset`, keeping `minimum` of it in every account they pay. The
        /// minimum must be at least the asset's `min_balance`. The Dao must
        /// hold more than `minimum` of `asset`, and gives the minimum to each
        /// approved Project and to each account a Project pays less than it.
        #[ink(message)]
        pub fn set_payment_asset(&mut self, asset: AssetId, minimum: u128) -> Result<()> {
            crate::payments::set_payment_asset(self, asset, minimum)
        }

        /// The account that decides disputes: governance once set, the
        /// operator before.
        #[ink(message)]
        pub fn dispute_resolver(&self) -> AccountId {
            crate::config::dispute_resolver(self)
        }

        /// Operator once, then governance only: make `account` the account
        /// that decides disputes.
        #[ink(message)]
        pub fn set_governance(&mut self, account: AccountId) -> Result<()> {
            crate::config::set_governance(self, account)
        }

        // Member registration, qualifications and capacity.

        #[ink(message)]
        pub fn register_worker(
            &mut self,
            request: RegisterWorkerCoreRequest,
            calendar_id: Id,
        ) -> Result<Effect> {
            crate::members::register_worker(self, request, calendar_id)
        }

        #[ink(message)]
        pub fn update_qualifications(&mut self, qualifications: Qualifications) -> Result<Effect> {
            crate::members::update_qualifications(self, qualifications)
        }

        #[ink(message)]
        pub fn set_calendar(&mut self, definition: CalendarDefinition) -> Result<Effect> {
            crate::calendar::set_calendar(self, definition)
        }

        #[ink(message)]
        pub fn set_worker_mode(&mut self, mode: WorkerMode) -> Result<Effect> {
            crate::members::set_worker_mode(self, mode)
        }

        #[ink(message)]
        pub fn promote_coordinator(&mut self, account: AccountId) -> Result<Effect> {
            crate::members::promote_coordinator(self, account)
        }

        #[ink(message)]
        pub fn worker(&self, account: AccountId) -> Option<WorkerCore> {
            crate::members::worker(self, account)
        }

        #[ink(message)]
        pub fn workers(&self) -> Vec<WorkerCore> {
            crate::members::workers(self)
        }

        #[ink(message)]
        pub fn calendar(&self, account: AccountId) -> Result<CalendarView> {
            crate::calendar::calendar(self, account)
        }
        #[ink(message)]
        pub fn calendar_available(&self, account: AccountId, week: Week) -> Result<u32> {
            crate::calendar::calendar_available(self, account, week)
        }
        #[ink(message)]
        pub fn calendar_allocation(
            &self,
            account: AccountId,
            window: WeekWindow,
            minutes: u32,
        ) -> Result<Vec<(Week, u32)>> {
            crate::calendar::calendar_allocation(self, account, window, minutes)
        }

        // Catalog and skill requests.

        #[ink(message)]
        pub fn catalog(&self) -> CatalogSeed {
            crate::catalog::catalog(self)
        }

        #[ink(message)]
        pub fn upsert_catalog_entry(
            &mut self,
            kind: CatalogKind,
            id: u32,
            content: MetadataCommitmentV1,
        ) -> Result<Effect> {
            crate::catalog::upsert_catalog_entry(self, kind, id, content)
        }

        #[ink(message)]
        pub fn delete_catalog_entry(&mut self, kind: CatalogKind, id: u32) -> Result<Effect> {
            crate::catalog::delete_catalog_entry(self, kind, id)
        }

        #[ink(message)]
        pub fn create_skill_request(
            &mut self,
            role_ids: Vec<u32>,
            content: MetadataCommitmentV1,
            request_id: Id,
        ) -> Result<Effect> {
            crate::catalog::create_skill_request(self, role_ids, content, request_id)
        }

        #[ink(message)]
        pub fn decide_skill_request(
            &mut self,
            request_id: Id,
            decision: SkillRequestDecision,
        ) -> Result<Effect> {
            crate::catalog::decide_skill_request(self, request_id, decision)
        }

        #[ink(message)]
        pub fn skill_requests(&self) -> Vec<SkillRequestView> {
            crate::catalog::skill_requests(self)
        }

        // DAO policy.

        #[ink(message)]
        pub fn compensation_policy(&self) -> u8 {
            crate::config::compensation_policy(self)
        }

        #[ink(message)]
        pub fn set_compensation_policy(&mut self, percent: u8) -> Result<Effect> {
            crate::config::set_compensation_policy(self, percent)
        }

        #[ink(message)]
        pub fn score_policy(&self) -> ScorePolicy {
            crate::config::score_policy(self)
        }

        #[ink(message)]
        pub fn set_score_policy(&mut self, policy: ScorePolicy) -> Result<Effect> {
            crate::config::set_score_policy(self, policy)
        }

        // Projects and dispute lookup.

        #[ink(message)]
        pub fn create_project(
            &mut self,
            content: MetadataCommitmentV1,
            seed: [u8; 32],
        ) -> Result<Effect> {
            crate::projects::create_project(self, content, seed)
        }

        #[ink(message)]
        pub fn project_address(&self, id: Id) -> Option<AccountId> {
            crate::projects::project_address(self, id)
        }

        #[ink(message)]
        pub fn resolve_project(&self, id: Id) -> Result<AccountId> {
            crate::projects::resolve_project(self, id)
        }

        #[ink(message)]
        pub fn projects(&self) -> Vec<(Id, AccountId)> {
            crate::projects::projects(self)
        }

        #[ink(message)]
        pub fn dispute_project(&self, id: Id) -> Option<Id> {
            crate::projects::dispute_project(self, id)
        }

        #[ink(message)]
        pub fn disputes(&self) -> Vec<(Id, Id)> {
            crate::projects::disputes(self)
        }

        // Money.

        /// The asset new Projects are paid in, and the minimum every account
        /// keeps.
        #[ink(message)]
        pub fn payment_asset(&self) -> Option<PaymentAsset> {
            crate::payments::payment_asset(self)
        }

        // Validation queries.

        #[ink(message)]
        pub fn validate_qualifications(&self, qualifications: Qualifications) -> Result<()> {
            crate::catalog::validate_qualifications(self, qualifications)
        }

        #[ink(message)]
        pub fn validate_task_assignees(&self, accounts: Vec<AccountId>) -> Result<()> {
            crate::members::validate_task_assignees(self, accounts)
        }

        // Project hooks: caller permissions are enforced in the implementation.

        /// Authorized-Project hook: select and reserve a complete team atomically.
        #[ink(message)]
        pub fn assign_team(
            &mut self,
            project_id: Id,
            client: AccountId,
            coordinator: AccountId,
            milestones: Vec<Milestone>,
            seed: [u8; 32],
        ) -> Result<Vec<Vec<(u32, AccountId)>>> {
            crate::matching::assign_team(self, project_id, client, coordinator, milestones, seed)
        }

        /// Registered-Project hook for a milestone's settlement: apply the
        /// votes in order. The Project pays out of its escrow.
        #[ink(message)]
        pub fn settle_milestone(&mut self, votes: Vec<SettlementVote>) -> Result<()> {
            crate::members::settle_milestone(self, votes)
        }

        /// Registered-Project hook for a dispute's decision: check that
        /// `decider` decides disputes, or is a coordinator while the Dao has
        /// no governance and the dispute was `answered` or its time to
        /// answer is over. The Project pays out of its escrow.
        #[ink(message)]
        pub fn settle_dispute(&mut self, decider: AccountId, answered: bool) -> Result<()> {
            crate::config::settle_dispute(self, decider, answered)
        }

        /// Registered-Project hook for an approval: select and reserve the
        /// team of the calling Project, give the Project the payment asset's
        /// minimum, and return the asset. The Project takes the escrow from
        /// the client.
        #[ink(message)]
        pub fn assign_project_team(
            &mut self,
            client: AccountId,
            coordinator: AccountId,
            milestones: Vec<Milestone>,
            seed: [u8; 32],
        ) -> Result<(Teams, PaymentAsset)> {
            crate::matching::assign_project_team(self, client, coordinator, milestones, seed)
        }

        /// Registered-Project hook before paying `account` less than the
        /// minimum: give `account` the minimum of `payment` unless it holds
        /// some, so that the chain accepts the payment.
        #[ink(message)]
        pub fn provide_minimum(&mut self, payment: PaymentAsset, account: AccountId) -> Result<()> {
            crate::payments::provide_minimum(self, payment, account)
        }

        /// Project-controller hook for a new task: check that the assignees
        /// are registered, then allocate the next global task ID.
        #[ink(message)]
        pub fn allocate_task(&mut self, assignees: Vec<AccountId>) -> Result<u32> {
            crate::projects::allocate_task(self, assignees)
        }

        /// Registered-Project hook for a changed proposal: record the
        /// Project's identities, then check and record the roles and skills
        /// the proposal references, or forget the proposal if given none.
        /// Returns the coordinator's compensation percent.
        #[ink(message)]
        pub fn record_proposal(
            &mut self,
            identities: ProjectIdentities,
            proposal_id: Id,
            qualifications: Option<Qualifications>,
        ) -> Result<u8> {
            crate::projects::record_proposal(self, identities, proposal_id, qualifications)
        }

        /// Registered-Project hook: record a new submission after the ones
        /// the calling Project has.
        #[ink(message)]
        pub fn record_submission(&mut self, submission: Id) -> Result<()> {
            crate::projects::record_submission(self, submission)
        }

        #[ink(message)]
        pub fn set_proposal_references(
            &mut self,
            proposal_id: Id,
            qualifications: Option<Qualifications>,
        ) -> Result<()> {
            crate::projects::set_proposal_references(self, proposal_id, qualifications)
        }

        #[ink(message)]
        pub fn register_dispute(&mut self, id: Id) -> Result<()> {
            crate::projects::register_dispute(self, id)
        }

        /// Record a reason only for the calling registered Project.
        #[ink(message)]
        pub fn append_reason(&mut self, project_id: Id, bytes: Vec<u8>) -> Result<()> {
            crate::projects::append_reason(self, project_id, bytes)
        }

        /// Authorized-Project hook for replay-protected final evaluation contributions.
        #[ink(message)]
        pub fn apply_reputation(
            &mut self,
            project_id: Id,
            author: AccountId,
            votes: Vec<Contribution>,
        ) -> Result<()> {
            crate::members::apply_reputation(self, project_id, author, votes)
        }

        // Component hooks: fixture controller before factory setup, registered Projects afterward.

        /// Authorized-controller query returning the selected coordinator and generated project ID.
        #[ink(message)]
        pub fn select_coordinator(
            &self,
            client: AccountId,
            week: Week,
            seed: [u8; 32],
        ) -> Result<(AccountId, Id)> {
            crate::matching::select_coordinator(self, client, week, seed)
        }

        #[ink(message)]
        pub fn reserve_calendar(
            &mut self,
            worker: AccountId,
            window: WeekWindow,
            minutes: u32,
            reference: ReservationView,
        ) -> Result<()> {
            crate::calendar::reserve_calendar(self, worker, window, minutes, reference)
        }
    }
}
