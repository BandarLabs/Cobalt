// What the tests of names and roles ask of a page, for a suite that has come
// without its own script for that. Written after how the tests use it.
"use strict";
const AriaUtils = (() => {
  const all = (selector) => {
    const found = document.querySelectorAll(selector);
    if (!found.length) throw new Error(`nothing is ${selector}`);
    return [...found];
  };
  const title = (e, i, what) => e.dataset.testname || `${what} ${i + 1}`;
  const each = (selector, what, check) =>
    all(selector).forEach((e, i) =>
      promise_test(() => check(e), title(e, i, what)),
    );
  const role = async (e) =>
    assert_equals(await test_driver.get_computed_role(e), e.dataset.expectedrole, e.outerHTML);
  const label = async (e) =>
    assert_equals(await test_driver.get_computed_label(e), e.dataset.expectedlabel, e.outerHTML);
  return {
    verifyRolesBySelector: (s) => each(s, "role", role),
    verifyLabelsBySelector: (s) => each(s, "label", label),
    verifyRolesAndLabelsBySelector: (s) =>
      each(s, "role and label", async (e) => {
        await role(e);
        await label(e);
      }),
    verifyGenericRolesBySelector: (s) =>
      each(s, "generic", async (e) => {
        const is = await test_driver.get_computed_role(e);
        assert_in_array(is, ["generic", "none", ""], e.outerHTML);
      }),
    assignAndVerifyRolesByRoleNames: (names) =>
      names.forEach((name) =>
        promise_test(async () => {
          const e = document.createElement("div");
          e.setAttribute("role", name);
          e.append("x");
          document.body.append(e);
          const is = await test_driver.get_computed_role(e);
          e.remove();
          assert_equals(is, name);
        }, `role: ${name}`),
      ),
  };
})();
