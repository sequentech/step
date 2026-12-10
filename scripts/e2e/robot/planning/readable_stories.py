# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Reader-facing scenarios for the finite planning model. The functions never call STEP."""


def words(value):
    names = {
        "allowed-with-msg": "allow and display a message",
        "allowed-with-msg-and-alert": "allow after a warning",
        "not-allowed-with-msg-and-alert": "refuse advancement and show a warning",
        "not-allowed-with-msg-and-disable": "disable the extra choice",
        "warn-only-in-review": "warn on review",
        "warn-invalid-implicit-and-explicit": "warn about implicit and explicit invalid votes",
        "allowed-with-exclusive-explicit": "make the invalid mark exclusive",
        "not-allowed-warn-and-dialog": "require a correction after a warning",
        "allowed-warn-and-dialog": "warn and let the voter continue",
        "two-votable": "two contests open to votes",
        "one-votable": "one contest open to votes",
        "one-votable-one-acclaimed": "one open contest and one acclaimed contest",
        "omitted": "default",
        "at-capacity": "last-fitting-name",
        "one-over-capacity": "first-name-too-long",
    }
    return names.get(value, value.replace("-", " ").replace("_", " ").lower())


def authoring(r):
    # One public operation per scope keeps the four stories reviewable.
    changes = {
        "event": (
            "skip the election chooser for one eligible election",
            "the voter goes straight to the one eligible election",
            "the voter still sees the chooser",
        ),
        "election": (
            "require the security confirmation on the start screen",
            "Start stays disabled until the voter confirms",
            "Start is available without the confirmation",
        ),
        "contest": (
            "forbid leaving Mayor blank",
            "the voter must select a candidate before leaving Mayor",
            "the voter can leave Mayor blank",
        ),
        "candidate": (
            "disable candidate Ada",
            "Ada is absent from the voter’s choices",
            "Ada remains available to choose",
        ),
    }
    scope = r["scope"]
    actor = "An editor" if r["actor"] == "editor" else "A view-only administrator"
    entry = (
        "the admin form" if r["entry"] == "admin-form" else "an election fixture import"
    )
    change, changed, original = changes[scope]
    publication = (
        "An authorized publisher publishes the first ballot."
        if r["publication"] == "first-publication"
        else "An authorized publisher republishes after the attempt."
    )
    given = f"{actor} has a draft with one eligible election. The chooser is visible, Start is enabled, Mayor permits an empty vote, and Ada can be selected."
    when = f"The administrator tries to {change} through {entry}. {publication}"
    if r["actor"] == "editor":
        expected = f"The saved setting survives reload and {changed}."
    else:
        expected = f"The original setting survives reload and {original}."
    return f"{actor} tries to {change}", given, when, expected


def layout(r):
    given = f"A {words(r['algorithm'])} contest uses {words(r['order'])} order on a {r['viewport']} screen."
    layout_name = (
        "the default layout" if r["layout"] == "omitted" else words(r["layout"])
    )
    when = f"The voter chooses Ada with the {r['input']} using {layout_name}."
    expected = "The review and the opened challenge both identify Ada."
    if r["layout"] == "paper-grid":
        visible = "a list" if r["algorithm"] == "instant-runoff" else "a paper grid"
        expected = f"The voter sees {visible}. {expected}"
    return (
        "Can the voter find Ada and keep that choice on review?",
        given,
        when,
        expected,
    )


def marks(r):
    gestures = {
        "one-ordinary": (
            "chooses Ada",
            "The selection contains Ada alone and falls below the two-choice minimum.",
        ),
        "two-ordinary": (
            "chooses Ada and Bo",
            "Review shows Ada and Bo with a valid two-choice selection.",
        ),
        "leave-empty": (
            "leaves the contest empty",
            "The selection contains no candidate. No candidate receives a mark.",
        ),
        "attempt-four": (
            "chooses Ada, Bo and Cy, then tries to add Di",
            "Di becomes the fourth selected candidate, above the maximum of three.",
        ),
        "mark-invalid-then-ordinary": (
            "marks the contest invalid, then tries to select Ada",
            "Ada is selected alongside the explicit-invalid mark.",
        ),
    }
    gesture, expected = gestures[r["gesture"]]
    if (
        r["gesture"] == "attempt-four"
        and r["over"] == "not-allowed-with-msg-and-disable"
    ):
        expected = "The fourth choice stays unmarked. Ada, Bo and Cy remain selected."
    if r["gesture"] == "attempt-four" and r["over"] == "not-allowed-with-msg-and-alert":
        expected = "Di can be marked, but the voter must remove an extra choice before advancing."
    if (
        r["gesture"] == "mark-invalid-then-ordinary"
        and r["invalid"] == "allowed-with-exclusive-explicit"
    ):
        expected = "Selecting Ada clears the explicit-invalid mark."
    if r["gesture"] == "one-ordinary":
        if r["invalid"] == "not-allowed":
            expected = "Ada is selected but the voter must correct the below-minimum selection before continuing."
        elif r["invalid"] in ("warn", "warn-invalid-implicit-and-explicit"):
            expected = "A below-minimum warning appears. The voter can proceed after the warning."
        else:
            expected = "Ada remains selected and the below-minimum selection is an implicit ballot error."
    if r["gesture"] == "two-ordinary":
        expected = "Ada and Bo satisfy the minimum of two and remain selected."
        if r["under"] == "warn-and-alert":
            expected += " The voter sees the under-maximum warning before review."
        if r["under"] == "warn-and-confirm-in-review":
            expected += " The voter must confirm the unfilled choice on review."
    if r["gesture"] == "leave-empty" and r["blank"] == "not-allowed":
        expected = "The voter cannot advance with the empty contest."
    given = f"The contest requests two to three choices. Blank policy is {words(r['blank'])}, undervote is {words(r['under'])}, overvote is {words(r['over'])} and invalid vote is {words(r['invalid'])}."
    return f"The voter {gesture}", given, f"The voter {gesture}.", expected


def ranks(r):
    actions = {
        "strict-transfer": (
            "four voters rank A first, three B, and two C then B",
            "C is eliminated and B wins the next round five to four.",
        ),
        "exhausted-ranking": (
            "four rank A, three B and two rank only C",
            "Two ballots exhaust after C leaves and A beats B four to three.",
        ),
        "attempt-equal-ranks": (
            "the voter tries to give Ada and Bo the same rank",
            "The duplicate-rank warning appears. "
            + (
                "The voter can continue past the warning."
                if r["duplicates"].startswith("allowed")
                else "The voter must correct the ranking before continuing."
            ),
        ),
        "attempt-gap": (
            "the voter tries to leave the second rank empty between two choices",
            "The gap warning appears. "
            + (
                "The voter can continue past the warning."
                if r["gaps"].startswith("allowed")
                else "The voter must correct the gap before continuing."
            ),
        ),
        "partial-elimination-tie": (
            "four voters rank A alone, two B alone and two C alone",
            "B and C tie for last in the first round and both leave. A wins with four active votes. No external or random tie decision is recorded.",
        ),
        "full-tie": (
            "two voters rank A alone and two B alone",
            (
                "The tally waits for an external winner decision. After the administrator chooses B from the tied set, the rerun should record B in the round and give B first position in the published results. Compare the two outputs."
                if r["tie_breaking"] == "external-procedure"
                else "The lottery records a winner from A and B. The stored winning position must belong to that same candidate."
            ),
        ),
    }
    action, expected = actions[r["ballots"]]
    given = f"A one-seat ranked contest uses {words(r['tie_breaking'])} for ties, {words(r['duplicates'])} for duplicate ranks and {words(r['gaps'])} for gaps."
    return expected.split(".")[0], given, action[0].upper() + action[1:] + ".", expected


def whole_ballot(r):
    contests = {
        "two-votable": "both contests accept votes",
        "one-votable-one-acclaimed": "only Mayor accepts votes and Council is acclaimed",
        "all-acclaimed": "both contests are acclaimed",
    }
    given = f"In Mayor and Council, {contests[r['contest_set']]}. Encryption is {words(r['contest_encryption'])}. Election-wide decline is {r['decline_to_vote_policy']} and whole-ballot blanks are {r['blank_ballots_policy']}."
    packed = r["contest_encryption"] == "multiple-contests"
    actions = {
        "look-for-decline": (
            "looks for the option to decline the election",
            (
                "The voter can decline and the tally records one decline per votable contest."
                if packed and r["decline_to_vote_policy"] == "enabled"
                else "The election-wide decline action is unavailable."
            ),
        ),
        "leave-all-empty": (
            "leaves all votable contests empty",
            (
                "The packed ballot carries the whole-blank flag."
                if packed and r["blank_ballots_policy"] == "enabled"
                else "No whole-blank flag is set. Each empty contest keeps its contest-level blank meaning."
            ),
        ),
        "mark-one-contest-explicit-blank": (
            "marks Mayor explicitly blank",
            "Mayor retains the explicit blank candidate. Council receives no explicit blank choice.",
        ),
        "mark-one-contest-explicit-invalid": (
            "marks Mayor invalid",
            "Mayor is explicitly invalid and Council receives no invalid mark. The election decline remains clear.",
        ),
        "ordinary-selection": (
            "selects Ada for Mayor",
            "Mayor records Ada once and the election decline and whole-blank flags are clear.",
        ),
    }
    action, expected = actions[r["gesture"]]
    if r["contest_set"] == "all-acclaimed":
        action = "opens the election and looks for the voting action"
        expected = "Both contests are acknowledged as acclaimed. Finishing produces zero cast ballots."
    return expected.split(".")[0], given, f"The voter {action}.", expected


def slates(r):
    actions = {
        "select-first": (
            "selects the first slate",
            "Ada and Bo are selected for their respective contests.",
        ),
        "replace-with-second": (
            "selects the first slate and then the second",
            "Cy and Di replace Ada and Bo in their respective contests.",
        ),
        "edit-one-member": (
            "selects the first slate and changes the Mayor choice from Ada to Cy",
            "Review shows Cy for Mayor and Bo for Council.",
        ),
        "clear-selection": (
            "selects the first slate and clears its choices",
            "Neither Ada nor Bo remains selected.",
        ),
    }
    action, expected = actions[r["gesture"]]
    given = f"The slates pair Ada with Bo and Cy with Di. The {r['viewport']} view uses {words(r['order'])} order and {r['mobile_candidate_lists']} mobile lists."
    return expected.rstrip("."), given, f"The voter {action}.", expected


def write_ins(r):
    standard = r["base32_writeins"] != "false"
    alphabet = "the restricted alphabet" if standard else "UTF-8 text"
    name = "A" if r["text_class"] == "alphabet-member" else "é"
    given = f"A single-contest ballot has a write-in slot. Write-ins are {'enabled' if r['allow_writeins'] == 'true' else 'disabled'} and the style uses {alphabet}."
    when = f"The voter tries a name made of {name}, using the {words(r['length'])} fixture."
    if r["allow_writeins"] == "false":
        expected = "The voter cannot enter a write-in name."
    elif standard and name == "é":
        expected = (
            "The restricted alphabet cannot encode the submitted name as entered."
        )
    elif r["length"] == "one-over-capacity":
        expected = (
            "The submitted name exceeds capacity and cannot round-trip as entered."
        )
    else:
        expected = f"The opened challenge recovers the fixture's {name} text in the write-in slot."
    return "Can the voter submit this write-in name?", given, when, expected


def review(r):
    count = r["eligible_elections"]
    given = f"The voter has {count} eligible elections. Skipping the chooser is {r['skip_election_list']}. Security confirmation is {r['security_confirmation']} and cast confirmation is {r['cast_confirm']}."
    chooser = (
        "The chooser is bypassed."
        if count == "one" and r["skip_election_list"] == "true"
        else "The chooser is shown."
    )
    security = (
        "Start is disabled until the voter checks the security confirmation."
        if r["security_confirmation"] == "mandatory"
        else "Start is available without a security confirmation."
    )
    if r["action"] == "cast":
        confirm = (
            "A cast confirmation dialog appears and the voter confirms it."
            if r["cast_confirm"] == "true"
            else "Submission proceeds without a cast confirmation dialog."
        )
        return (
            "Can this voter finish the cast?",
            given,
            "The voter selects Ada, completes the required confirmations and submits once.",
            f"{chooser} {security} {confirm} The history contains one accepted ballot.",
        )
    access = {
        "show": "An audit action is visible on review.",
        "not-show": "The review offers no voter audit action.",
        "show-in-help": "The voter can open the audit action through Help.",
    }
    return (
        "Where can this voter challenge the ballot?",
        given,
        f"The voter reaches review with audit access set to {words(r['audit_button'])}.",
        f"{chooser} {security} {access[r['audit_button']]}",
    )


def envelope(r):
    single = r["contest_encryption"] == "single-contest"
    count = 2 if r["contest_set"] == "two-votable" else 1
    output = (
        f"{count} ciphertext{'s' if count > 1 else ''}, one per votable contest"
        if single
        else "one packed ciphertext"
    )
    given = f"The style has {words(r['contest_set'])}, {words(r['contest_encryption'])} encryption, {words(r['signing'])} and {words(r['write_in'])} for write-in text. The packed-mode fixture is {words(r['packed_capacity'])}."
    signing = {
        "no-signature": "The voter signature and its public key are absent.",
        "with-signature": "The envelope carries the voter public key and a verifiable voter signature.",
        "with-credential": "The voter signature verifies and the envelope carries the credential from the configured issuer.",
    }[r["signing"]]
    return (
        "Can the voter verify the ballot created on review?",
        given,
        "The voter challenges a disposable ballot with the fixture's choices.",
        f"The opening verifies against {output}. The decoded IDs and write-in content match the fixture. {signing}",
    )


def channel(r):
    client = {
        "ONLINE": "an online voter",
        "KIOSK": "a kiosk voter",
        "TELEPHONE": "a telephone voter",
        "EARLY_VOTING": "an online voter in an early-voting area before ordinary voting starts",
    }[r["channel"]]
    accepted = (
        r["channel_enabled"] == "enabled"
        and r["window"] == "OPEN"
        and r["area_assignment"] == "assigned"
        and r["publication"] == "published"
    )
    result = (
        "One cast is accepted and appears in the voter's history."
        if accepted
        else "The attempt produces no accepted cast."
    )
    if accepted and r.get("box_receipts") == "signed-by-ballot-box":
        if r["channel"] == "TELEPHONE":
            result += " Telephone voting is exempt from the ballot-box signed receipt prerequisite."
        else:
            result += " The ballot box receives the ballot at review and its signed receipt accompanies the cast."
    given = f"The {words(r['channel'])} channel is {r['channel_enabled']} and {words(r['window'])}, outside any grace interval. The election is {r['publication']} and the voter is {r['area_assignment']}."
    return (
        (
            f"A voter can cast through {words(r['channel'])}"
            if accepted
            else f"This {words(r['channel'])} attempt yields no accepted cast"
        ),
        given,
        f"{client.capitalize()} tries to vote for Ada.",
        result,
    )


def revotes(r):
    choices = r["attempts"].split("-then-")
    limit = {"omitted": 1, "0": len(choices), "1": 1, "2": 2}[r["num_allowed_revotes"]]
    if r["between_attempts"] != "unchanged":
        limit = 1
    accepted = choices[:limit]
    limit_text = {
        "omitted": "the administrator leaves the cast limit unset",
        "0": "the administrator permits unlimited casts",
        "1": "the administrator permits one cast",
        "2": "the administrator permits two casts",
    }[r["num_allowed_revotes"]]
    changes = {
        "unchanged": "The election stays open in the same area.",
        "reassign-area": "The voter is moved to another area after the first cast.",
        "close-voting": "Voting closes after the first cast, with zero grace.",
    }
    steps = ", then ".join(choices)
    if r["between_attempts"] == "reassign-area":
        return (
            "Changing area prevents a second accepted cast",
            f"One voter is eligible and {limit_text}.",
            f"The voter tries {steps}. The administrator moves the voter to another area after A.",
            "The history contains only the accepted first cast. Later casts are refused. Record both area tallies for A as a characterization until the intended treatment of reassigned voters is established.",
        )
    return (
        f"{accepted[-1]} counts after the voter tries {steps}",
        f"One voter is eligible and {limit_text}.",
        f"The voter tries {steps}, in that order. {changes[r['between_attempts']]}",
        f"The voter receives {len(accepted)} accepted receipt{'s' if len(accepted) != 1 else ''}. Only {accepted[-1]} receives this voter's vote in the tally. Turnout is one.",
    )


def weights(r):
    mode = r["weighted_voting"]
    # A single area gives every voter the same area weight. The paired-area fixture weights North only.
    present_a = 5 if r["turnout"] == "one-abstention" else 6
    weight_a = (
        3 if mode == "areas-weighted-voting" and r["geography"] == "single-area" else 1
    )
    weight_b = 1 if mode == "disabled-weighted-voting" else 3
    area = (
        "Everyone belongs to one area."
        if r["geography"] == "single-area"
        else "The A voters live in South and the B voters in North."
    )
    if mode == "areas-weighted-voting":
        policy = (
            "The only area has weight three."
            if r["geography"] == "single-area"
            else "North has weight three and South has weight one."
        )
    elif mode == "voters-weighted-voting":
        policy = "The five B voters have weight three, everyone else has weight one, and every area has weight one."
    else:
        policy = "All voter and area weights are one."
    given = f"Six voters support A and five support B. {area} {policy}"
    action = (
        "One A supporter abstains." if present_a == 5 else "All eleven voters turn out."
    )
    return (
        "Do vote weights change totals while preserving turnout?",
        given,
        f"{action} The trustees complete the {words(r['tally'])} tally.",
        f"A receives {present_a * weight_a}, B receives {5 * weight_b}, and the cast history shows {present_a + 5} distinct voters.",
    )


def sheets(r):
    old = r["history"] == "prior-approved-version"
    expected = (
        (3, 1) if r["latest_status"] == "APPROVED" else ((1, 2) if old else (0, 0))
    )
    history = (
        "An earlier approved version contributed A1/B2."
        if old
        else "This is the first version."
    )
    given = f"A {words(r['sheet_channel'])} ballot box belongs to North. {history} The latest sheet lists A3/B1."
    when = f"The latest version has status {r['latest_status']}. The administrator reads the {r['scope']} breakdown after the {r['tally']} tally."
    return (
        "Which version of the tally sheet counts?",
        given,
        when,
        f"This box contributes A{expected[0]}/B{expected[1]} exactly once to the selected breakdown.",
    )


def system(r):
    ranked = r["algorithm"] == "instant-runoff"
    weighted = r["weight"] == "area-weighted"
    children = r["geography"] == "parent-and-two-children"
    sheets_included = r["paper_sheet"] == "approved"
    area = (
        "North and South are sibling areas."
        if children
        else "Everyone votes in one area."
    )
    weights_given = (
        "North has weight three and South has weight one."
        if children
        else "The sole area has weight three."
    )
    if not weighted:
        weights_given = "Every area has weight one."
    given = f"A two-contest election uses {words(r['contest_encryption'])} encryption. {area} {weights_given}"
    when = f"After the {words(r['ceremony'])} ceremony the voters use the {r['browser_client']} portal."
    if ranked:
        when += " Four voters rank A alone, three B alone, and two C then B. In the two-area case only the C-first voters belong to North."
        if weighted and children:
            expected = "A starts with four, B with three and C with six. B leaves and three votes exhaust. C wins six to four."
        elif weighted:
            expected = "C leaves and its votes transfer to B. The weighted result is B fifteen, A twelve."
        else:
            expected = "C leaves and both C ballots transfer to B. B wins five to four."
    elif sheets_included:
        when += " The electronic groups cast A2/B1 and A0/B2. The approved sheets add A1/B2 and A3/B0, combined into one sheet in the one-area case."
        expected = "The combined result is A6/B5."
        if weighted:
            expected = (
                "The North and South breakdowns are A7/B5 and A3/B2. The parent receives A10/B7."
                if children
                else "Weighting the electronic ballots and adding the approved sheet gives A10/B11."
            )
    else:
        when += " Six voters choose A and five choose B. In the two-area case the B voters are in North."
        if weighted:
            expected = (
                "A receives 6 and B 15, with turnout eleven."
                if children
                else "Six A and five B voters produce A18/B15 at weight three. Turnout is eleven."
            )
        else:
            expected = "A receives 6 and B 5, with turnout eleven."
    # Council is a separate one-seat plurality contest on every style. All electronic voters choose X.
    council = (13 if children else 27) if ranked and weighted else (9 if ranked else 11)
    if not ranked and weighted:
        council = 21 if children else 33
    if sheets_included:
        # These paper sheets report only the first contest. The Council breakdown is purely electronic.
        council = (11 if children else 15) if weighted else 5
    when += " Every electronic voter also selects X for Council. The sheets apply only to the first contest."
    expected += f" Council records X with {council}."
    return (
        "Does the full election produce the hand-counted result?",
        given,
        when,
        expected,
    )


def codec_guards(r):
    mixes = {
        "plurality-only": "two plurality contests",
        "plurality-and-irv": "one plurality contest and one ranked contest",
        "irv-only": "two ranked contests",
    }
    given = f"A ballot with {mixes[r['contest_mix']]} uses {words(r['encoding'])} encryption."
    when = (
        "The voter prepares a ballot using the real browser encoder."
        if r["consumer"] == "browser-wasm"
        else "The Rust encoder prepares the fixture's valid choices."
    )
    refused = (
        r["contest_mix"] != "plurality-only" and r["encoding"] == "multiple-contests"
    )
    if refused:
        return (
            "A ranked contest cannot enter a packed ballot",
            given,
            when,
            "Encoding reports that the packed format supports only plurality-at-large. No cast ballot is produced.",
        )
    expected = (
        "Both contests recover their original choices when the challenge is opened."
    )
    return "Both eligible contests survive encoding", given, when, expected


def early_voting(r):
    early = (
        r["area_early"] == "allowed"
        and r["early_status"] == "OPEN"
        and r["online_status"] == "NOT_STARTED"
    )
    ordinary = r["online_status"] == "OPEN"
    outcome = (
        "The cast is accepted as early voting."
        if early
        else (
            "The cast is accepted as ordinary online voting."
            if ordinary
            else "The voter receives no accepted cast."
        )
    )
    return (
        "Which voting period admits the online voter?",
        f"The area is {words(r['area_early'])} for early voting. Early voting is {words(r['early_status'])} and ordinary online voting is {words(r['online_status'])}.",
        "An assigned voter uses the online portal and submits one ballot.",
        outcome,
    )


def anonymity(r):
    size = int(r["cohort"])
    given = f"An occupied batch contains {size} people, with {words(r['weight'])} weights. The small-batch policy is {r['policy']}."
    if size >= 5:
        outcome = "The cohort meets the five-person threshold and the tally proceeds."
    elif r["policy"] == "refuse":
        outcome = "The tally is refused because the occupied cohort has fewer than five people."
    else:
        outcome = "A small-batch warning is recorded and the tally proceeds."
    return (
        "Can the tally run with this many people in the batch?",
        given,
        "The trustees start the tally.",
        outcome,
    )


def weight_guards(r):
    changes = {
        "control": "all safeguards remain satisfied",
        "delegation": "delegated voting is enabled",
        "included-decoded-ballots": "decoded ballots are included in the results",
        "approved-sheet": "the election has an approved tally sheet",
        "area-weight-three": "a published area has weight three",
        "ranked-contest": "the published election contains a votable ranked contest",
    }
    outcome = (
        "The tally can start and produce a result."
        if r["change"] == "control"
        else "Tally creation is refused for this combination, and this request produces no results."
    )
    return (
        "Can the administrator combine this setting with individual voter weights?",
        f"Voters have individual weights and {changes[r['change']]}.",
        f"The administrator requests a tally through {words(r['entry'])}.",
        outcome,
    )


def candidate_types(r):
    restricted = r["type_limit"] == "one"
    same = r["selections"] == "Ada-and-Bo"
    given = "Mayor allows two selections overall. Ada and Bo share one candidate type and Cy belongs to another. "
    given += (
        "The type shared by Ada and Bo permits only one selection."
        if restricted
        else "There is no separate type limit."
    )
    action = f"The voter chooses {r['selections'].replace('-', ' ')} using {words(r['encoding'])} encryption."
    if restricted and same:
        if r["encoding"] == "single-contest":
            expected = "Record the browser's warning. The per-contest decoder flags the type limit and the accepted reference ballot is implicitly invalid."
        else:
            expected = "Compare the browser's validation with packed decoding and the tally. Record any disagreement with the one-per-type rule as a characterization."
    else:
        expected = (
            "Both selected IDs are retained and the type rule contributes no error."
        )
    return (
        "Does the candidate-type limit agree across the portal and the tally?",
        given,
        action,
        expected,
    )


def delegation(r):
    count = int(r["delegators"])
    enabled = r["delegation"] == "on"
    own = r["own_ballot"] == "one-for-Ada"
    given = f"Delegation is {r['delegation']}. The representative has {count} assigned delegators and every person and area has weight one."
    action = "The representative casts for Bo. " + (
        "One assigned delegator also casts for Ada."
        if own
        else "No assigned delegator casts a separate ballot."
    )
    if enabled and own:
        expected = f"Record two accepted cast histories and one vote for Ada. On OVCS Bo receives {count}. Compare the release represented total with its eligibility query and record any discrepancy separately."
    else:
        expected = f"Bo receives {count + 1 if enabled else 1} and Ada receives {int(own)}. There are {1 + int(own)} accepted cast histories."
    return (
        "How many votes does the representative's ballot carry?",
        given,
        action,
        expected,
    )


STORIES = {
    "authoring": authoring,
    "layout": layout,
    "marks": marks,
    "ranks": ranks,
    "whole-ballot": whole_ballot,
    "slates": slates,
    "write-ins": write_ins,
    "review": review,
    "envelope": envelope,
    "channel": channel,
    "revotes": revotes,
    "weights": weights,
    "sheets": sheets,
    "system": system,
    "codec-guards": codec_guards,
    "early-voting": early_voting,
    "anonymity": anonymity,
    "weight-guards": weight_guards,
    "candidate-types": candidate_types,
    "delegation": delegation,
}


def describe(battery, factors):
    title, given, when, then = STORIES[battery](factors)
    return {"title": title, "given": given, "when": when, "then": then}
