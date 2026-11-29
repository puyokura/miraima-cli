//! Wire definitions: endpoint paths and request-body shapes.
//!
//! Every path and body field here was established by analysis of the shipped
//! package. Where the live service was probed without a credential, the
//! `evidence` field records the status it returned; where it was not probed,
//! `evidence` says so instead of asserting a status. The analysis artifacts
//! themselves are not published.
//!
//! This module deliberately depends on nothing else in the crate. The
//! constants form the recorded inventory, so a path that is documented but not
//! yet exposed through a command stays here instead of being deleted.
#![allow(dead_code)]

/// Base URL observed in the app's network configuration.
pub const BASE_URL: &str = "https://api.miraima.app";

/// Endpoint used to prove a token is live (auth boundary, measured 401 without it).
pub const USER_ME: &str = "/user/me";
pub const AUTH_LOGIN_MOBILE: &str = "/auth/login/mobile";
pub const AUTH_REFRESH_MOBILE: &str = "/auth/refresh/mobile";

// Read endpoints. Where a path was requested without a token, its measured
// status is recorded below; paths added without such a probe are `unmeasured`.
pub const MARKET_LIST: &str = "/prediction-market";
pub const MARKET_DETAIL: &str = "/prediction-market/details3/{id}";
pub const MARKET_HISTORY: &str = "/prediction-market/history/{id}";
pub const MARKET_PROBABILITY: &str = "/prediction-market/probability-history/{id}";
pub const MARKET_CATEGORIES: &str = "/categories";
pub const MARKET_LABELS: &str = "/prediction-market/labels2";
pub const MY_ENTRIES: &str = "/prediction-market/my-entries2";
pub const SOLD_ENTRIES: &str = "/prediction-market/sold-entries";
pub const MY_RESULTS: &str = "/prediction-market/my-results";
pub const MY_RESULTS_GROUPED: &str = "/prediction-market/my-results/grouped-by-choice";
pub const ENTRY_STATUS: &str = "/prediction-market/{marketId}/entry-status";
pub const REWARD_HISTORY: &str = "/user/reward-history2";
pub const LOGIN_BONUS: &str = "/user/login-bonus";
pub const TUTORIAL_BONUSES: &str = "/user/me/tutorial-step-bonuses";
pub const ENTRY_STREAK: &str = "/user/entry-streak";
pub const LEADERBOARD_GLOBAL: &str = "/leaderboard/global";
pub const LEADERBOARD_ME: &str = "/leaderboard/my-global-rank";
pub const OPERATOR_NOTICES: &str = "/operator-notifications";
pub const USER_NOTIFICATIONS: &str = "/user/me/notifications";
pub const FAQ_ITEMS: &str = "/faqs/items";
pub const FAQ_SECTIONS: &str = "/faqs/sections";
pub const APP_VERSION: &str = "/app-version/android";
pub const MAINTENANCE: &str = "/maintenance";
pub const FEATURE_FLAGS: &str = "/feature-flags";

// Write endpoints.
pub const ENTRY_CREATE: &str = "/prediction-market/entries";
pub const ENTRY_CLAIM: &str = "/prediction-market/entries/{id}/claim";
pub const ENTRY_SELL_QUOTE: &str = "/prediction-market/entries/{entryId}/sell-quote";
pub const ENTRY_SELL: &str = "/prediction-market/entries/{entryId}/sell";
pub const ENTRY_SHARES: &str = "/prediction-market/{predictionMarketId}/entry-shares";
pub const CLAIM_PRIZE: &str = "/prediction-market/{predictionMarketId}/claim-prize";
pub const CLAIM_PARTICIPATION_PRIZE: &str =
    "/prediction-market/{predictionMarketId}/claim-participation-prize";
pub const CLAIM_ALL_PRIZES: &str = "/prediction-market/claim-prizes";
pub const CLAIM_PRIZES_ESTIMATE: &str = "/prediction-market/claim-prizes/estimate";
pub const LOGIN_BONUS_RECEIVE: &str = "/user/login-bonus/receive";
pub const TUTORIAL_BONUS_CLAIM: &str = "/user/me/tutorial-step-bonuses";
pub const COUPON_REDEEM: &str = "/coupons/redeem";
pub const BOOKMARK_ADD: &str = "/prediction-market/bookmarks/{marketId}";
pub const BOOKMARK_REMOVE: &str = "/prediction-market/bookmarks/{marketId}";
pub const NOTIFICATIONS_READ: &str = "/user/me/notifications/read";

/// Static inventory used by `doctor` and by the MCP tool descriptions.
pub struct Endpoint {
    pub method: &'static str,
    pub path: &'static str,
    pub auth: bool,
    /// What the live service answered when the path was requested without a
    /// token: `200` means public, `401` means the route exists and needs auth,
    /// `400` means the route exists and rejected the probe's parameters.
    /// `unmeasured` means the path was never probed without a credential, so
    /// no status is asserted for it.
    pub evidence: &'static str,
    pub note: &'static str,
}

pub const ENDPOINTS: &[Endpoint] = &[
    Endpoint {
        method: "GET",
        path: USER_ME,
        auth: true,
        evidence: "401",
        note: "auth boundary probe",
    },
    Endpoint {
        method: "GET",
        path: MARKET_LIST,
        auth: false,
        evidence: "200",
        note: "market list",
    },
    Endpoint {
        method: "GET",
        path: MARKET_DETAIL,
        auth: false,
        evidence: "400",
        note: "market detail",
    },
    Endpoint {
        method: "GET",
        path: MARKET_HISTORY,
        auth: false,
        evidence: "400",
        note: "probability history",
    },
    Endpoint {
        method: "GET",
        path: MARKET_PROBABILITY,
        auth: false,
        evidence: "200",
        note: "probability timeline",
    },
    Endpoint {
        method: "GET",
        path: MARKET_CATEGORIES,
        auth: false,
        evidence: "200",
        note: "categories",
    },
    Endpoint {
        method: "GET",
        path: MARKET_LABELS,
        auth: false,
        evidence: "200",
        note: "label tree",
    },
    Endpoint {
        method: "GET",
        path: MY_ENTRIES,
        auth: true,
        evidence: "401",
        note: "my positions",
    },
    Endpoint {
        method: "GET",
        path: SOLD_ENTRIES,
        auth: true,
        evidence: "401",
        note: "sold positions",
    },
    Endpoint {
        method: "GET",
        path: MY_RESULTS,
        auth: true,
        evidence: "401",
        note: "my results",
    },
    Endpoint {
        method: "GET",
        path: MY_RESULTS_GROUPED,
        auth: true,
        evidence: "401",
        note: "grouped results",
    },
    Endpoint {
        method: "GET",
        path: ENTRY_STATUS,
        auth: true,
        evidence: "401",
        note: "first-entry flag",
    },
    Endpoint {
        method: "GET",
        path: REWARD_HISTORY,
        auth: true,
        evidence: "401",
        note: "reward ledger",
    },
    Endpoint {
        method: "GET",
        path: LOGIN_BONUS,
        auth: true,
        evidence: "401",
        note: "login bonus state",
    },
    Endpoint {
        method: "GET",
        path: TUTORIAL_BONUSES,
        auth: true,
        evidence: "401",
        note: "mission/bonus steps",
    },
    Endpoint {
        method: "GET",
        path: ENTRY_STREAK,
        auth: true,
        evidence: "401",
        note: "entry streak",
    },
    Endpoint {
        method: "GET",
        path: LEADERBOARD_GLOBAL,
        auth: false,
        evidence: "200",
        note: "ranking",
    },
    Endpoint {
        method: "GET",
        path: LEADERBOARD_ME,
        auth: true,
        evidence: "401",
        note: "my rank",
    },
    Endpoint {
        method: "GET",
        path: OPERATOR_NOTICES,
        auth: false,
        evidence: "200",
        note: "operator notices",
    },
    Endpoint {
        method: "GET",
        path: USER_NOTIFICATIONS,
        auth: true,
        evidence: "401",
        note: "user notifications",
    },
    Endpoint {
        method: "GET",
        path: FAQ_ITEMS,
        auth: false,
        evidence: "200",
        note: "faq items",
    },
    Endpoint {
        method: "GET",
        path: APP_VERSION,
        auth: false,
        evidence: "200",
        note: "app version",
    },
    Endpoint {
        method: "GET",
        path: MAINTENANCE,
        auth: false,
        evidence: "200",
        note: "maintenance flag",
    },
    Endpoint {
        method: "POST",
        path: ENTRY_CREATE,
        auth: true,
        evidence: "unmeasured",
        note: "free entry (consumes allowance)",
    },
    Endpoint {
        method: "POST",
        path: ENTRY_CLAIM,
        auth: true,
        evidence: "unmeasured",
        note: "claim a free entry",
    },
    Endpoint {
        method: "POST",
        path: ENTRY_SELL,
        auth: true,
        evidence: "unmeasured",
        note: "sell a position",
    },
    Endpoint {
        method: "PUT",
        path: CLAIM_PRIZE,
        auth: true,
        evidence: "unmeasured",
        note: "claim a prize",
    },
    Endpoint {
        method: "POST",
        path: LOGIN_BONUS_RECEIVE,
        auth: true,
        evidence: "unmeasured",
        note: "claim login bonus",
    },
    Endpoint {
        method: "POST",
        path: TUTORIAL_BONUS_CLAIM,
        auth: true,
        evidence: "unmeasured",
        note: "claim mission bonus",
    },
    Endpoint {
        method: "POST",
        path: COUPON_REDEEM,
        auth: true,
        evidence: "unmeasured",
        note: "redeem coupon",
    },
    // Remaining paths the client calls. These were not probed without a
    // credential, so they carry no measured status either.
    Endpoint {
        method: "GET",
        path: CLAIM_PRIZES_ESTIMATE,
        auth: true,
        evidence: "unmeasured",
        note: "bulk claim preview",
    },
    Endpoint {
        method: "GET",
        path: ENTRY_SELL_QUOTE,
        auth: true,
        evidence: "unmeasured",
        note: "sale preview",
    },
    Endpoint {
        method: "GET",
        path: FAQ_SECTIONS,
        auth: false,
        evidence: "unmeasured",
        note: "faq sections",
    },
    Endpoint {
        method: "GET",
        path: FEATURE_FLAGS,
        auth: false,
        evidence: "unmeasured",
        note: "feature flags",
    },
    Endpoint {
        method: "POST",
        path: BOOKMARK_ADD,
        auth: true,
        evidence: "unmeasured",
        note: "bookmark a market",
    },
    Endpoint {
        method: "POST",
        path: CLAIM_ALL_PRIZES,
        auth: true,
        evidence: "unmeasured",
        note: "claim every prize",
    },
    Endpoint {
        method: "POST",
        path: NOTIFICATIONS_READ,
        auth: true,
        evidence: "unmeasured",
        note: "mark notifications read",
    },
];

/// Endpoints that cannot be completed headlessly, with the measured/structural reason.
pub const NOT_HEADLESS: &[(&str, &str)] = &[
    ("POST /user/applovin-reward/{entryToken}",
     "The reward is keyed by a token minted by the AppLovin ad SDK after a verified video view; \
      the token cannot be produced without the ad SDK's server-side attestation."),
    ("POST /point-withdrawals/withdrawal, /point-withdrawals/gift-email",
     "Withdrawal requires Coincheck account linking plus SMS/LINE identity verification, \
      both of which are gated by the native SDK flow and out-of-band codes."),
    ("POST /phone-number/activation-code, /phone-number/verify",
     "The activation code is delivered by SMS to a phone number bound to the account."),
    ("POST /line-verification/verify",
     "Requires a LINE SDK access token issued by the LINE app on the device."),
    ("PUT /user/me, PUT /user/me/public-profile/photo, PUT /user/me/friend-profile/photo",
     "Multipart uploads of image files bound to camera/photo picker output."),
];
