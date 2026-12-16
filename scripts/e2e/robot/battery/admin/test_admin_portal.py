# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Selectors and address checks of the admin browser adapter."""

import os
import contextlib
import unittest
from unittest import mock

from scripts.e2e.robot.battery.admin import AdminPortal as admin
from scripts.e2e.robot.battery.admin import framing


class SelectorTests(unittest.TestCase):
    def test_a_select_is_the_combobox_of_the_innermost_form_control_holding_its_input(self):
        self.assertEqual(
            admin.select_box("presentation.elections_order"),
            'form div.MuiFormControl-root:has(input[name="presentation.elections_order"])'
            ':not(:has(div.MuiFormControl-root input[name="presentation.elections_order"]))'
            ' [role="combobox"]',
        )

    def test_a_select_is_not_looked_up_by_an_id_or_class_react_admin_derives(self):
        selector = admin.select_box("presentation.under_vote_policy")
        self.assertNotIn("mui-component-select", selector)
        self.assertNotIn("ra-input-", selector)

    def test_a_select_can_be_scoped_to_the_area_drawer_form(self):
        self.assertTrue(
            admin.select_box("description", ".MuiDrawer-paper form").startswith(".MuiDrawer-paper form ")
        )

    def test_an_option_is_picked_by_its_value_in_that_select_menu(self):
        self.assertEqual(
            admin.select_option("presentation.under_vote_policy", "warn-and-alert"),
            '[id="menu-presentation.under_vote_policy"] li[role="option"]'
            '[data-value="warn-and-alert"]',
        )

    def test_text_and_switch_inputs_are_found_by_their_bound_source(self):
        self.assertEqual(
            admin.bound_input("type"), 'input[name="type"], textarea[name="type"]'
        )


class AddressTests(unittest.TestCase):
    ORIGIN = "http://127.0.0.1:3002"

    def test_a_tree_link_is_found_by_the_record_route(self):
        self.assertEqual(
            admin.tree_link("sequent_backend_contest", "c-1"),
            'a[href="/sequent_backend_contest/c-1"]',
        )

    def test_a_form_is_reached_from_the_event_down_to_its_own_level(self):
        self.assertEqual([kind for kind, _ in admin.tree_levels("event")], ["event"])
        self.assertEqual(
            [kind for kind, _ in admin.tree_levels("candidate")],
            ["event", "election", "contest", "candidate"],
        )

    def test_an_unknown_form_has_no_tree_path(self):
        with self.assertRaises(ValueError):
            admin.tree_levels("area")

    def test_save_is_a_button_of_the_form_toolbar_react_admin_draws(self):
        self.assertEqual(admin.SAVE, 'form [role="toolbar"] button')
        self.assertNotIn("RaToolbar-root", admin.SAVE)

    def test_every_form_names_the_permission_its_save_needs(self):
        # OVCS CandidateDataForm.tsx:95-99 offers Save with candidate-write.
        self.assertEqual(admin.SAVE_PERMISSION["candidate"], "candidate-write")
        self.assertEqual(
            set(admin.SAVE_PERMISSION),
            {"event", "election", "contest", "candidate", "area", "settings"},
        )

    def test_the_ovcs_candidate_form_saves_with_candidate_write(self):
        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "ovcs"}):
            self.assertEqual(admin.save_permission("candidate"), "candidate-write")
            self.assertEqual(admin.save_permission("contest"), "contest-write")

    def test_the_release_candidate_form_saves_with_contest_write(self):
        # release-10.1 CandidateDataForm.tsx:95 offers Save with contest-write.
        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"}):
            self.assertEqual(admin.save_permission("candidate"), "contest-write")
            self.assertEqual(
                {form: admin.save_permission(form) for form in admin.SAVE_PERMISSION if form != "candidate"},
                {form: value for form, value in admin.SAVE_PERMISSION.items() if form != "candidate"},
            )

    def test_no_scoped_selector_starts_with_its_own_scope_element(self):
        scopes = {"form": "form", "accordion": ".MuiAccordion-root", "sidebar": admin.SIDEBAR}
        inner = dict(admin.SCOPED)
        inner["sidebar"] = (*inner["sidebar"], admin.tree_link("sequent_backend_election", "e-1"))
        for scope, selectors in inner.items():
            for selector in selectors:
                with self.subTest(scope=scope, selector=selector):
                    self.assertFalse(selector.split()[0].startswith(scopes[scope]))

    def test_the_edited_form_is_filtered_by_a_toolbar_relative_to_it(self):
        self.assertEqual(admin.TOOLBAR, '[role="toolbar"]')
        self.assertEqual(admin.FORM_TOOLBAR, 'form [role="toolbar"]')

    def test_the_portal_origin_ignores_path_and_query(self):
        self.assertEqual(admin.admin_origin("http://127.0.0.1:3002/x?y=1"), self.ORIGIN)

    def test_a_portal_page_is_on_the_admin_origin(self):
        self.assertTrue(
            admin.on_admin_portal(f"{self.ORIGIN}/sequent_backend_election_event", self.ORIGIN)
        )

    def test_a_realm_page_or_another_origin_is_not_the_portal(self):
        self.assertFalse(admin.on_admin_portal("http://keycloak:8090/realms/t/x", self.ORIGIN))
        self.assertFalse(admin.on_admin_portal(f"{self.ORIGIN}/realms/t/login", self.ORIGIN))


class FakeLocator:
    def __init__(self, count=0):
        self._count = count

    def count(self):
        return self._count

    def filter(self, has=None):
        return self


class FakePage:
    def __init__(self, url, password_fields=0):
        self.url = url
        self.password_fields = password_fields
        self.selectors = []

    def locator(self, selector):
        self.selectors.append(selector)
        if selector == 'input[type="password"]':
            return FakeLocator(self.password_fields)
        return FakeLocator(1)


class ChainLocator:
    """Records every selector and role lookup made from it, and what was clicked or awaited."""

    def __init__(self, log, path):
        self.log, self.path = log, path

    def locator(self, selector):
        return ChainLocator(self.log, self.path + [selector])

    def get_by_role(self, role, name=None, exact=False):
        return ChainLocator(self.log, self.path + [f"role={role}[{name}]"])

    @property
    def first(self):
        return self

    def click(self, timeout=None):
        self.log.append(("click", " >> ".join(self.path)))

    def wait_for(self, timeout=None):
        self.log.append(("wait", " >> ".join(self.path)))

    def count(self):
        return 1


class ChainPage(ChainLocator):
    def __init__(self):
        super().__init__([], [])


class RecordPageTests(unittest.TestCase):
    """The event page stays drawn while the election page replaces it, and both have a Data tab."""

    def opened(self, form):
        adapter = admin.AdminPortal()
        adapter.page = ChainPage()
        with mock.patch.object(admin.AdminPortal, "_follow_tree"), \
                mock.patch.object(admin, "GraphqlTraffic") as traffic:  # fmt: skip
            adapter._open(form, form)
        traffic.return_value.settle.assert_called_once()
        return adapter.page.log

    def test_a_form_opens_once_the_reads_it_set_off_have_answered(self):
        adapter = admin.AdminPortal()
        adapter.page = ChainPage()
        order = []
        with mock.patch.object(admin.AdminPortal, "_follow_tree", side_effect=lambda *_: order.append("follow")), \
                mock.patch.object(admin, "GraphqlTraffic") as traffic:  # fmt: skip
            traffic.side_effect = lambda page: order.append("watch") or mock.DEFAULT
            traffic.return_value.settle.side_effect = lambda *a, **k: order.append("settle")
            adapter._open("candidate", "candidate Alice")
        self.assertEqual(order, ["watch", "follow", "settle"])
        self.assertEqual(adapter.form, "candidate")

    def test_a_form_that_does_not_open_stops_watching_the_traffic(self):
        adapter = admin.AdminPortal()
        adapter.page = ChainPage()
        with mock.patch.object(admin.AdminPortal, "_follow_tree", side_effect=TimeoutError("tree")), \
                mock.patch.object(admin, "GraphqlTraffic") as traffic:  # fmt: skip
            with self.assertRaises(TimeoutError):
                adapter._open("candidate", "candidate Alice")
        traffic.return_value.close.assert_called_once()
        traffic.return_value.settle.assert_not_called()

    def test_the_election_data_tab_is_clicked_on_the_election_page_once_it_is_drawn(self):
        self.assertEqual(
            self.opened("election"),
            [
                ("wait", ".election-box"),
                ("click", ".election-box >> role=tab[Data]"),
                ("wait", '.election-box form [role="toolbar"]'),
            ],
        )

    def test_the_event_data_tab_is_clicked_on_the_event_page(self):
        self.assertEqual(
            self.opened("event"),
            [
                ("wait", ".events-box"),
                ("click", ".events-box >> role=tab[Data]"),
                ("wait", '.events-box form [role="toolbar"]'),
            ],
        )

    def test_a_form_without_tabs_waits_for_its_toolbar_on_the_page(self):
        self.assertEqual(self.opened("contest"), [("wait", 'form [role="toolbar"]')])


class UrlWaiter:
    """A page that goes to `lands_on` when a URL is awaited, and records what it waits for."""

    def __init__(self, url, lands_on=None):
        self.url, self.lands_on, self.waited, self.log = url, lands_on, [], []

    def wait_for_url(self, predicate, timeout=None):
        self.waited.append(predicate)
        if self.lands_on:
            self.url = self.lands_on

    def locator(self, selector):
        return ChainLocator(self.log, [selector])


class EventListRedirectTests(unittest.TestCase):
    """The Election Events list sends the administrator on to its first event once it has loaded
    (ElectionEventList.tsx:84-95); a click made before that is overridden by it."""

    ORIGIN = "http://localhost:3002"

    def test_an_event_page_is_an_event_record_route(self):
        self.assertTrue(admin.is_event_page(f"{self.ORIGIN}/sequent_backend_election_event/e-1"))
        self.assertTrue(admin.is_event_page(f"{self.ORIGIN}/sequent_backend_election_event/e-1?tabIndex=1"))
        self.assertFalse(admin.is_event_page(f"{self.ORIGIN}/sequent_backend_election_event"))
        self.assertFalse(admin.is_event_page(f"{self.ORIGIN}/sequent_backend_election_event/"))
        self.assertFalse(admin.is_event_page(f"{self.ORIGIN}/settings"))
        self.assertFalse(admin.is_event_page(f"{self.ORIGIN}/"))

    def test_on_the_root_or_the_list_the_redirect_to_an_event_is_awaited(self):
        for path in ("/", "/sequent_backend_election_event", "/sequent_backend_election_event/"):
            page = UrlWaiter(self.ORIGIN + path)
            admin.await_event_list_redirect(page)
            self.assertEqual(len(page.waited), 1, path)
            self.assertTrue(page.waited[0](f"{self.ORIGIN}/sequent_backend_election_event/e-1"))
            self.assertFalse(page.waited[0](f"{self.ORIGIN}/sequent_backend_election_event"))

    def test_elsewhere_no_redirect_is_awaited(self):
        for path in ("/settings", "/sequent_backend_election_event/e-1", "/sequent_backend_election/x"):
            page = UrlWaiter(self.ORIGIN + path)
            admin.await_event_list_redirect(page)
            self.assertEqual(page.waited, [], path)

    def test_once_on_an_event_page_its_record_is_awaited_before_anything_is_clicked(self):
        """ElectionEventTabs shows a spinner until its record loads, then navigates to its own
        path ("Clean URL on mount"); a sidebar click made before that is undone by it."""
        page = UrlWaiter(f"{self.ORIGIN}/", lands_on=f"{self.ORIGIN}/sequent_backend_election_event/e-1")
        admin.await_event_list_redirect(page)
        self.assertEqual(page.log, [("wait", ".events-box")])
        page = UrlWaiter(f"{self.ORIGIN}/sequent_backend_election_event/e-1?tabIndex=1")
        admin.await_event_list_redirect(page)
        self.assertEqual(page.log, [("wait", ".events-box")])

    def test_off_an_event_page_no_record_is_awaited(self):
        for path in ("/settings", "/sequent_backend_election/x"):
            page = UrlWaiter(self.ORIGIN + path)
            admin.await_event_list_redirect(page)
            self.assertEqual(page.log, [], path)


class ScreenshotTests(unittest.TestCase):
    PORTAL = "http://localhost:3002/sequent_backend_candidate/c-1"

    def portal(self, page, form="candidate", edited=("type", "field")):
        adapter = admin.AdminPortal()
        adapter.page, adapter.form, adapter.edited = page, form, edited
        return adapter

    def shoot(self, adapter, name="candidate-type-saved"):
        with mock.patch.object(admin.framing, "clear_of") as framed:
            with mock.patch.object(admin.session, "screenshot") as shot:
                adapter.screenshot(name)
        return framed, shot

    def test_the_name_and_masks_bind_to_their_own_parameters(self):
        page, element = FakePage(self.PORTAL), FakeLocator(1)
        with mock.patch.object(admin.session, "screenshot") as shot:
            admin.capture(page, "candidate-type-saved", element)
        shot.assert_called_once_with(
            page, name="admin-screenshots/candidate-type-saved", mask=(), element=element
        )

    def test_a_string_given_as_masks_is_refused(self):
        with mock.patch.object(admin.session, "screenshot") as shot:
            with self.assertRaisesRegex(TypeError, "not one string"):
                admin.capture(FakePage(self.PORTAL), "x", FakeLocator(1), mask="header")
        shot.assert_not_called()

    def test_the_capture_is_the_edited_control_not_the_form(self):
        page = FakePage(self.PORTAL)
        _, shot = self.shoot(self.portal(page))
        self.assertIsNotNone(shot.call_args.kwargs["element"])
        self.assertIn(admin.field_root("type", "form"), page.selectors)
        self.assertNotIn("form", page.selectors)

    def test_a_switch_is_captured_with_its_label(self):
        page = FakePage(self.PORTAL)
        self.shoot(self.portal(page, edited=("presentation.is_category_list", "switch")))
        self.assertIn('form label:has(input[name="presentation.is_category_list"])', page.selectors)

    def test_the_control_is_kept_clear_of_the_app_bar_before_the_capture(self):
        framed, shot = self.shoot(self.portal(FakePage(self.PORTAL)))
        self.assertEqual(framed.call_args.args[2], admin.APP_BAR)
        self.assertIs(framed.call_args.args[1], shot.call_args.kwargs["element"])

    def test_the_account_menu_is_masked_by_keyword(self):
        _, shot = self.shoot(self.portal(FakePage(self.PORTAL)))
        self.assertEqual(shot.call_args.kwargs["mask"], (admin.ACCOUNT,))
        self.assertEqual(len(shot.call_args.args), 1)

    def test_a_case_that_changed_nothing_has_no_screenshot(self):
        with self.assertRaisesRegex(AssertionError, "no control was changed"):
            self.shoot(self.portal(FakePage(self.PORTAL), edited=None))

    def test_a_field_root_is_the_innermost_form_control_with_the_field(self):
        root = admin.field_root("type", "form")
        self.assertTrue(root.startswith("form div.MuiFormControl-root:has("))
        self.assertIn('textarea[name="type"]', root)
        self.assertIn(':not(:has(div.MuiFormControl-root input[name="type"], div.MuiFormControl-root textarea[name="type"]))', root)

    def test_a_keycloak_page_is_still_refused(self):
        page = FakePage("http://keycloak:8090/realms/tenant-t/protocol/openid-connect/auth")
        adapter = self.portal(page)
        with mock.patch.dict(os.environ, {"KEYCLOAK_URL": "http://keycloak:8090/"}):
            with mock.patch.object(admin.session, "screenshot") as shot:
                with self.assertRaisesRegex(AssertionError, "No screenshot"):
                    adapter.screenshot("x")
        shot.assert_not_called()

    def test_a_page_with_a_password_field_is_still_refused(self):
        adapter = self.portal(FakePage(self.PORTAL, password_fields=1))
        with mock.patch.object(admin.session, "screenshot") as shot:
            with self.assertRaisesRegex(AssertionError, "password field"):
                adapter.screenshot("x")
        shot.assert_not_called()


class Box:
    def __init__(self, x, y, width, height):
        self.box = {"x": x, "y": y, "width": width, "height": height}
        self.scrolled = 0

    def count(self):
        return 1

    def bounding_box(self):
        return dict(self.box)

    def scroll_into_view_if_needed(self, timeout=None):
        self.scrolled += 1


class WheelPage:
    """A page whose content moves by the wheel distance; the bar stays where it is drawn."""

    def __init__(self, bar, target, moves=True):
        self.bar, self.target, self.moves, self.wheels = bar, target, moves, []
        self.mouse = self

    def locator(self, selector):
        return self.bar

    def move(self, x, y):
        pass

    def wheel(self, dx, dy):
        self.wheels.append(dy)
        if self.moves:
            self.target.box["y"] -= dy

    def wait_for_timeout(self, ms):
        pass


class FramingTests(unittest.TestCase):
    def test_boxes_that_only_touch_do_not_overlap(self):
        self.assertFalse(framing.overlaps({"x": 0, "y": 0, "width": 10, "height": 64},
                                          {"x": 0, "y": 64, "width": 10, "height": 30}))  # fmt: skip
        self.assertTrue(framing.overlaps({"x": 0, "y": 0, "width": 10, "height": 64},
                                         {"x": 0, "y": 40, "width": 10, "height": 30}))  # fmt: skip

    def test_a_control_under_the_bar_is_scrolled_down_below_it(self):
        bar, target = Box(0, 0, 1200, 64), Box(300, 20, 400, 56)
        page = WheelPage(bar, target)
        framing.clear_of(page, target, admin.APP_BAR, "app bar")
        self.assertEqual(page.wheels, [-(64 - 20 + framing.MARGIN_PX)])
        self.assertFalse(framing.overlaps(target.box, bar.box))

    def test_a_control_already_clear_is_not_scrolled(self):
        bar, target = Box(0, 0, 1200, 64), Box(300, 200, 400, 56)
        page = WheelPage(bar, target)
        framing.clear_of(page, target, admin.APP_BAR, "app bar")
        self.assertEqual(page.wheels, [])
        self.assertEqual(target.scrolled, 1)

    def test_a_control_still_under_the_bar_is_refused(self):
        bar, target = Box(0, 0, 1200, 64), Box(300, 20, 400, 56)
        page = WheelPage(bar, target, moves=False)
        with self.assertRaisesRegex(AssertionError, "app bar still overlaps"):
            framing.clear_of(page, target, admin.APP_BAR, "app bar", timeout_ms=300)

    def test_a_region_beside_the_element_needs_no_scroll(self):
        actions, logo = Box(900, 0, 300, 47), Box(20, 5, 120, 37)
        self.assertEqual(framing.lift(logo.box, actions.box), 0)


class FakeSwitch:
    def __init__(self, checked, responds=True, disabled=False):
        self.checked, self.responds, self.disabled, self.clicks = checked, responds, disabled, 0

    def is_checked(self):
        return self.checked

    def is_disabled(self):
        return self.disabled

    def click(self):
        self.clicks += 1
        if self.responds:
            self.checked = not self.checked


class ToggleTests(unittest.TestCase):
    def test_a_switch_that_follows_the_click_passes(self):
        switch = FakeSwitch(False)
        admin.toggle(switch, switch, True, "presentation.is_category_list", lambda ms: None)
        self.assertTrue(switch.checked)
        self.assertEqual(switch.clicks, 1)

    def test_a_switch_that_ignores_the_click_fails_naming_the_state(self):
        switch = FakeSwitch(False, responds=False)
        with self.assertRaisesRegex(AssertionError, "does not let this administrator change .* stayed off"):
            admin.toggle(switch, switch, True, "presentation.is_category_list", lambda ms: None,
                         timeout_ms=300)  # fmt: skip

    def test_a_disabled_switch_is_not_clicked(self):
        switch = FakeSwitch(True, disabled=True)
        with self.assertRaisesRegex(AssertionError, "disabled, state stayed on"):
            admin.toggle(switch, switch, False, "x", lambda ms: None)
        self.assertEqual(switch.clicks, 0)

    def test_a_switch_already_in_the_wanted_state_is_refused(self):
        switch = FakeSwitch(True)
        with self.assertRaisesRegex(AssertionError, "already on"):
            admin.toggle(switch, switch, True, "x", lambda ms: None)

    def test_a_boolean_input_is_clicked_through_its_label_from_the_page(self):
        self.assertEqual(
            admin.switch_label("presentation.is_category_list"),
            'form label:has(input[name="presentation.is_category_list"])',
        )


class LeaveForTheEventListTests(unittest.TestCase):
    LIST = "http://localhost:3002/sequent_backend_election_event"

    def test_only_the_event_list_route_itself_is_the_list_view(self):
        self.assertTrue(admin.is_event_list(self.LIST))
        self.assertTrue(admin.is_event_list(self.LIST + "/?page=1"))
        self.assertFalse(admin.is_event_list(self.LIST + "/e-1"))
        self.assertFalse(admin.is_event_list("http://localhost:3002/settings"))

    def test_reopen_checks_the_original_area_even_if_save_already_closed_the_drawer(self):
        portal = admin.AdminPortal()
        portal.page = mock.MagicMock()
        portal._follow_tree = mock.Mock()
        portal._save_offered = mock.Mock()
        portal._record_of_form = mock.Mock(return_value=("sequent_backend_area", "area-2"))
        first, second = mock.Mock(), mock.Mock()
        # The drawer exists on the two visits. There is no form between them.
        portal._form = mock.Mock(side_effect=[first, second])
        portal.open_named_area("South")
        with mock.patch.object(admin, "leave_for_event_list") as leave:
            portal.reopen()
        self.assertIs(leave.call_args.args[2], first.element_handle.return_value)
        second.element_handle.assert_called_once()
        self.assertEqual(portal.owner, "area South")

    def test_leaving_waits_for_the_list_and_for_the_edited_node_itself_to_go(self):
        calls = []

        class Frame:
            url = self.LIST

        class Page:
            main_frame = Frame()

            @contextlib.contextmanager
            def expect_event(self, event, predicate, timeout):
                calls.append(("expect", event))
                yield
                calls.append(("list reached", predicate(self.main_frame)))

            url = self.LIST

            def wait_for_function(self, script, arg, timeout):
                calls.append(("gone", script, arg))

            def wait_for_url(self, predicate, timeout):
                calls.append(("sent on to an event", predicate(self.url + "/e-1"), predicate(self.url)))

        class Link:
            def click(self, timeout):
                calls.append(("click",))

        admin.leave_for_event_list(Page(), Link(), "edited-node")
        self.assertEqual(calls[0], ("expect", "framenavigated"))
        self.assertEqual(calls[1], ("click",))
        self.assertEqual(calls[2], ("list reached", True))
        self.assertEqual(calls[3], ("gone", "node => !node.isConnected", "edited-node"))
        self.assertEqual(calls[4], ("sent on to an event", True, False))
        self.assertEqual(len(calls), 5)


class FakeRequest:
    def __init__(self, body, url="http://localhost:3002/v1/graphql", method="POST"):
        self.post_data, self.url, self.method = body, url, method


class TrafficPage:
    """Emits the requests a test scripts for each frame the settle step waits for."""

    def __init__(self, script, urls=None):
        self.handlers, self.script, self.frames = {}, list(script), 0
        self.urls = list(urls or [])
        self.url = "http://localhost:3002/sequent_backend_election_event/e-1"

    def on(self, event, handler):
        self.handlers.setdefault(event, []).append(handler)

    def remove_listener(self, event, handler):
        self.handlers[event].remove(handler)

    def emit(self, event, request):
        for handler in list(self.handlers.get(event, [])):
            handler(request)

    def evaluate(self, script, arg=None):
        self.frames += 1
        if self.urls:
            self.url = self.urls.pop(0)
        for event, request in self.script.pop(0) if self.script else []:
            self.emit(event, request)

    def wait_for_timeout(self, ms):
        self.evaluate("")


class GraphqlTrafficTests(unittest.TestCase):
    REFRESH = FakeRequest('{"operationName":"getOne","query":"query getOne { x }"}')

    def test_settling_waits_for_the_requests_the_save_set_off_to_answer(self):
        page = TrafficPage([[("request", self.REFRESH)], [], [("requestfinished", self.REFRESH)], [], []])
        traffic = admin.GraphqlTraffic(page)
        traffic.settle(timeout_ms=10_000)
        self.assertEqual(traffic.pending, [])
        self.assertGreaterEqual(page.frames, 4)
        self.assertEqual(page.handlers, {"request": [], "requestfinished": [], "requestfailed": []})

    def test_a_failed_request_also_ends_its_wait(self):
        page = TrafficPage([[("request", self.REFRESH)], [("requestfailed", self.REFRESH)], [], []])
        admin.GraphqlTraffic(page).settle(timeout_ms=10_000)

    def test_requests_other_than_graphql_posts_are_not_waited_for(self):
        image = FakeRequest(None, url="http://localhost:3002/logo.png", method="GET")
        page = TrafficPage([[("request", image)], []])
        admin.GraphqlTraffic(page).settle(timeout_ms=10_000)

    def test_a_route_change_during_the_frames_is_not_settled(self):
        moved = "http://localhost:3002/sequent_backend_election_event/e-1/x"
        page = TrafficPage([[], []], urls=[moved, moved])
        admin.GraphqlTraffic(page).settle(timeout_ms=10_000)
        self.assertEqual(page.frames, 2)

    def test_a_request_that_never_answers_names_its_operation(self):
        page = TrafficPage([[("request", self.REFRESH)]])
        with self.assertRaisesRegex(AssertionError, "getOne"):
            admin.GraphqlTraffic(page).settle(timeout_ms=0)


class RedactionTests(unittest.TestCase):
    def test_ids_addresses_and_long_numbers_are_masked(self):
        text = "event 0b5e7c4a-1f2d-4e3b-9a8c-7d6e5f4a3b2c of ab@example.invalid at 123456"
        self.assertEqual(admin.redact(text), "event <id> of <email> at <n>")

    JWT = "eyJhbGciOiJSUzI1NiJ9" + ".eyJzdWIiOiJzeW50aGV0aWMifQ" + ".c3ludGhldGljLXNpZ25hdHVyZQ"
    BEARER = "Bearer " + "synthetic" * 4

    def test_token_shapes_are_masked_by_the_shared_diagnostics_redaction(self):
        text = admin.redact(f"token {self.JWT} header {self.BEARER}")
        self.assertNotIn("eyJ", text)
        self.assertNotIn("synthetic", text)
        self.assertIn("<redacted token>", text)

    def test_a_quote_is_redacted_before_it_is_cut(self):
        text = "x" * 150 + " " + self.JWT + " tail"
        quoted = admin.quote(text)
        self.assertLessEqual(len(quoted), admin.QUOTE_LIMIT)
        self.assertNotIn("eyJ", quoted)
        self.assertTrue(quoted.endswith("<redacted"), quoted[-20:])

    def test_the_page_description_masks_a_token_in_a_dialog(self):
        seen = {"path": "/x", "edited_form_connected": False, "forms_with_toolbar": 0, "tab": "",
                "dialogs": [f"Session {self.JWT}"], "alerts": [self.BEARER]}  # fmt: skip
        text = admin.describe_page(seen)
        self.assertNotIn("eyJ", text)
        self.assertNotIn("synthetic", text)

    def test_the_page_description_is_redacted_and_names_the_route(self):
        seen = {"path": "/sequent_backend_election_event/0b5e7c4a-1f2d-4e3b-9a8c-7d6e5f4a3b2c",
                "edited_form_connected": True, "forms_with_toolbar": 1, "tab": "Data",
                "dialogs": ["Leave? 1234"], "alerts": []}  # fmt: skip
        text = admin.describe_page(seen)
        self.assertIn("/sequent_backend_election_event/<id>", text)
        self.assertIn("edited form still on the page", text)
        self.assertIn("Leave? <n>", text)
        self.assertNotIn("0b5e7c4a", text)


class ReopenTests(unittest.TestCase):
    URL = "http://localhost:3002/v1/graphql"

    def test_a_route_may_carry_a_tab_after_the_record(self):
        self.assertTrue(admin.on_route("/sequent_backend_election_event/e-1/2", "/sequent_backend_election_event/e-1"))
        self.assertTrue(admin.on_route("/sequent_backend_election_event/e-1/", "/sequent_backend_election_event/e-1"))

    def test_another_record_is_not_the_route(self):
        self.assertFalse(admin.on_route("/sequent_backend_election_event/e-12", "/sequent_backend_election_event/e-1"))
        self.assertFalse(admin.on_route("/sequent_backend_election/x", "/sequent_backend_election_event/e-1"))

    def test_a_query_naming_the_table_and_id_is_a_fresh_read(self):
        body = '{"query":"query { sequent_backend_contest(where: {id: {_eq: $id}}) { id } }","variables":{"id":"c-1"}}'
        self.assertTrue(admin.reads_record("POST", self.URL, body, "sequent_backend_contest", "c-1"))

    def test_a_mutation_or_another_record_is_not_a_fresh_read(self):
        save = '{"query":"mutation { update_sequent_backend_contest_by_pk }","variables":{"id":"c-1"}}'
        other = '{"query":"query { sequent_backend_contest }","variables":{"id":"c-2"}}'
        self.assertFalse(admin.reads_record("POST", self.URL, save, "sequent_backend_contest", "c-1"))
        self.assertFalse(admin.reads_record("POST", self.URL, other, "sequent_backend_contest", "c-1"))
        self.assertFalse(admin.reads_record("POST", self.URL, None, "sequent_backend_contest", "c-1"))


class PermissionRefusalTests(unittest.TestCase):
    def test_only_the_new_rows_permission_check_counts(self):
        error = {"message": "check constraint of an insert/update permission has failed",
                 "extensions": {"code": "permission-error"}}
        self.assertTrue(admin.permission_refusal({"errors": [error]}))
        for result in (
            {}, {"errors": []}, {"errors": [error, error]}, {"errors": [error], "data": {}},
            {"errors": [dict(error, message="some other permission")]},
            {"errors": [dict(error, extensions={"code": "validation-failed"})]},
        ):
            with self.subTest(result=result):
                self.assertFalse(admin.permission_refusal(result))


class SaveMutationTests(unittest.TestCase):
    """The event form sends other mutations before its own update (custom URLs, voter
    authentication, realm attributes, results website: EditElectionEventDataForm.tsx:1400-1426),
    so a save is the mutation that writes the edited record, not the first one."""

    URL = "http://localhost:3002/v1/graphql"

    def body(self, text):
        return '{"query":"%s"}' % text

    def test_the_event_update_is_the_event_save(self):
        body = self.body("mutation { update_sequent_backend_election_event(where: {}) { affected_rows } }")
        self.assertTrue(admin.writes_record("POST", self.URL, body, "event"))

    def test_a_by_pk_update_is_also_the_save(self):
        body = self.body("mutation { update_sequent_backend_contest_by_pk(pk_columns: {}) { id } }")
        self.assertTrue(admin.writes_record("POST", self.URL, body, "contest"))

    def test_the_event_update_is_not_an_election_save(self):
        body = self.body("mutation { update_sequent_backend_election_event(where: {}) { affected_rows } }")
        self.assertFalse(admin.writes_record("POST", self.URL, body, "election"))

    def test_other_mutations_of_the_event_form_are_not_its_save(self):
        for text in ("mutation SetCustomUrls { set_custom_urls(key: login) { success } }",
                     "mutation { manage_election_event_realm_attributes { id } }"):
            self.assertFalse(admin.writes_record("POST", self.URL, self.body(text), "event"))

    def test_a_query_naming_the_table_is_not_a_save(self):
        body = self.body("query { update_sequent_backend_tenant }")
        self.assertFalse(admin.writes_record("POST", self.URL, body, "settings"))

    def test_the_area_drawer_saves_through_its_upsert_action(self):
        # Area/FormContent.tsx:80 and queries/UpsertArea.ts: upsert_area, not a table update.
        body = self.body("mutation UpsertArea($id: String) { upsert_area(id: $id) { id } }")
        self.assertTrue(admin.writes_record("POST", self.URL, body, "area"))

    def test_tenant_screens_save_the_tenant_row(self):
        body = self.body("mutation { update_sequent_backend_tenant(where: {}) { affected_rows } }")
        self.assertTrue(admin.writes_record("POST", self.URL, body, "settings"))


class OvcsControlTests(unittest.TestCase):
    def test_a_bound_radio_is_found_by_its_source_and_value(self):
        # react-admin RadioButtonGroupInput and PrivacySettings.tsx:36-46 name the group by source.
        self.assertEqual(
            admin.bound_radio("presentation.network_data_policy", "do-not-store"),
            'input[type="radio"][name="presentation.network_data_policy"][value="do-not-store"]',
        )

    def test_an_unnamed_radio_group_is_found_by_its_label_element(self):
        # EventTimeZoneSettings.tsx:181-183 and VotingLifecycleSettings.tsx:149-156.
        self.assertEqual(
            admin.labelled_radio("event-log-time-zone", "primary"),
            '[role="radiogroup"][aria-labelledby="event-log-time-zone"] '
            'input[type="radio"][value="primary"]',
        )

    def test_a_plain_select_option_is_picked_by_value_in_the_open_listbox(self):
        self.assertEqual(
            admin.listbox_option("force-default"),
            '[role="listbox"] li[role="option"][data-value="force-default"]',
        )

    def test_a_zone_label_names_the_city_the_picker_shows(self):
        # TimeZonePicker shows "(GMT+09:00) Tokyo"; searchTimeZones ranks the exact city first.
        self.assertEqual(admin.zone_city("Asia/Tokyo"), "Tokyo")
        self.assertEqual(admin.zone_city("America/Argentina/Buenos_Aires"), "Buenos Aires")


class SettingSetTests(unittest.TestCase):
    """Several settings changed in one save: each is driven through the control it is bound to."""

    def test_a_checkbox_bound_to_the_source_is_a_switch(self):
        self.assertEqual(admin.control_kind(checkboxes=1, radios=0), "switch")

    def test_radios_named_by_the_source_are_a_radio_group(self):
        self.assertEqual(admin.control_kind(checkboxes=0, radios=2), "radio")

    def test_anything_else_is_a_select(self):
        self.assertEqual(admin.control_kind(checkboxes=0, radios=0), "select")

    def test_a_switch_value_is_true_or_false(self):
        self.assertEqual(admin.switch_state("true"), "on")
        self.assertEqual(admin.switch_state("false"), "off")
        with self.assertRaises(ValueError):
            admin.switch_state("yes")

    def test_shown_json_is_compared_as_data_not_as_text(self):
        # SettingsLookAndFeel.tsx shows help links with JSON.stringify(links, null, 2).
        self.assertTrue(admin.same_json('[\n  {\n    "url": "u"\n  }\n]', '[{"url": "u"}]'))
        self.assertFalse(admin.same_json('[{"url": "v"}]', '[{"url": "u"}]'))
        self.assertFalse(admin.same_json("not json", '[{"url": "u"}]'))


if __name__ == "__main__":
    unittest.main()


class FakeCdp:
    def __init__(self):
        self.sent = []

    def send(self, method, params):
        self.sent.append((method, params))


class FakeContext:
    def __init__(self):
        self.cdp = FakeCdp()
        self.pages = []

    def new_cdp_session(self, page):
        self.pages.append(page)
        return self.cdp


class ZonePage:
    def __init__(self):
        self.context = FakeContext()


class PinnedZoneTests(unittest.TestCase):
    def test_the_page_is_given_the_zone_through_chromium_emulation(self):
        page = ZonePage()
        session = admin.pin_time_zone(page, "Europe/Madrid")
        self.assertIs(session, page.context.cdp)
        self.assertEqual(page.context.pages, [page])
        self.assertEqual(
            page.context.cdp.sent, [("Emulation.setTimezoneOverride", {"timezoneId": "Europe/Madrid"})]
        )

    def test_an_unknown_zone_is_refused_before_the_browser_is_asked(self):
        page = ZonePage()
        with self.assertRaises(ValueError):
            admin.pin_time_zone(page, "Mars/Olympus")
        self.assertEqual(page.context.cdp.sent, [])

    def test_the_local_time_a_pinned_zone_shows_for_a_stored_instant(self):
        self.assertEqual(admin.local_minutes("2026-12-31T10:00:00.000Z", "Europe/Madrid"), "2026-12-31T11:00")
        self.assertEqual(admin.local_minutes("2027-07-15T10:00:00.000Z", "Europe/Madrid"), "2027-07-15T12:00")

    def test_the_instant_a_local_time_is_stored_as_in_a_pinned_zone(self):
        self.assertEqual(admin.stored_instant("2027-01-15T10:30", "Europe/Madrid"), "2027-01-15T09:30:00.000Z")
        self.assertEqual(admin.stored_instant("2027-07-15T10:30", "Europe/Madrid"), "2027-07-15T08:30:00.000Z")


class AutocompleteTests(unittest.TestCase):
    def test_a_reference_autocomplete_is_found_by_its_source_name_inside_the_scope(self):
        self.assertEqual(
            admin.autocomplete_input("parent_id", ".MuiDrawer-paper form"),
            '.MuiDrawer-paper form input[role="combobox"][name="parent_id"]',
        )

    def test_the_chips_of_an_array_autocomplete(self):
        self.assertEqual(
            admin.autocomplete_chips("area_contest_ids", ".MuiDrawer-paper form"),
            '.MuiDrawer-paper form .MuiAutocomplete-root:has(input[role="combobox"][name="area_contest_ids"]) .MuiChip-label',
        )

    def test_an_area_row_is_edited_through_its_own_edit_icon(self):
        self.assertEqual(
            admin.area_edit("Robot second area"),
            'tr:has(.area-name:text-is("Robot second area")) .edit-area-icon',
        )


class FixtureAreaTests(unittest.TestCase):
    def document(self):
        area = {"id": "a1", "name": "Council district", "parent_id": None, "annotations": {"weight": 2},
                "presentation": {}}  # fmt: skip
        return {"areas": [area], "area_contests": [{"id": "l1", "area_id": "a1", "contest_id": "c1"}]}

    def test_a_new_area_copies_the_first_with_a_new_id_and_no_parent_or_contests(self):
        document = self.document()
        added = admin.add_area(document, "Robot second area")
        self.assertEqual([area["name"] for area in document["areas"]], ["Council district", "Robot second area"])
        self.assertIs(document["areas"][1], added)
        self.assertNotEqual(added["id"], "a1")
        self.assertIsNone(added["parent_id"])
        self.assertEqual(added["annotations"], {})
        self.assertEqual(document["area_contests"], [{"id": "l1", "area_id": "a1", "contest_id": "c1"}])
        self.assertEqual(document["areas"][0]["annotations"], {"weight": 2})

    def test_an_area_name_is_used_once(self):
        document = self.document()
        with self.assertRaises(ValueError):
            admin.add_area(document, "Council district")
