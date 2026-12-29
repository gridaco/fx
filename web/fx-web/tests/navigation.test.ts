import { describe, expect, test } from "bun:test";
import type { CanvasStep } from "../src/graph";
import { StepNavigation, WorkflowNavigation } from "../src/navigation";

describe("step inspection", () => {
  const step = (id: string, kind?: CanvasStep["kind"]): CanvasStep =>
    ({ id, source_id: id, title: "Repeated title", subtitle: "", state: "planned", pending: false, kind });

  test("follows the current Steps list, including repeated takes and imported workflows", () => {
    const nodes = [step("draw#2"), step("image", "value"), step("draw#10"), step("child", "workflow")];
    const navigation = new StepNavigation(nodes);
    expect(navigation.steps.map((node) => node.id)).toEqual(["draw#2", "draw#10", "child"]);
    expect(navigation.adjacent("draw#2", "ArrowRight")).toBe("draw#10");
    expect(navigation.adjacent("child", "ArrowLeft")).toBe("draw#10");
    expect(navigation.adjacent("draw#10", "ArrowRight")).toBe("child");
    expect(navigation.adjacent("draw#10", "Tab")).toBeNull();
    expect(nodes[1].id).toBe("image");
  });

  test("starts at the matching end without a step selected and never wraps", () => {
    const navigation = new StepNavigation([step("first"), step("last")]);
    for (const selected of [null, "note", "another scope"]) {
      expect(navigation.adjacent(selected, "ArrowRight")).toBe("first");
      expect(navigation.adjacent(selected, "ArrowLeft")).toBe("last");
    }
    expect(navigation.adjacent("last", "ArrowRight")).toBeNull();
    expect(navigation.adjacent("first", "ArrowLeft")).toBeNull();
    expect(new StepNavigation([]).adjacent(null, "ArrowRight")).toBeNull();
    expect(new StepNavigation([step("value", "value")]).adjacent(null, "ArrowLeft")).toBeNull();
  });
});

describe("workflow navigation", () => {
  test("keeps repeated occurrences distinct and restores selection at every level", () => {
    const navigation = new WorkflowNavigation();
    const scopes = [
      { id: "import#1", title: "First import", parent: null },
      { id: "import#2", title: "Second import", parent: null },
      { id: "nested#1.1", title: "Nested", parent: "import#1" },
    ];
    const before = JSON.stringify(scopes);
    navigation.setScopes(scopes, "Root");
    navigation.select("scope:import#1");
    expect(navigation.open("nested#1.1")).toBeFalse();
    expect(navigation.open("unknown")).toBeFalse();
    expect(navigation.open("import#1")).toBeTrue();
    navigation.select("instance:local#1");
    expect(navigation.open("nested#1.1")).toBeTrue();
    navigation.select("instance:inside#1");
    expect(navigation.getSnapshot().breadcrumbs.map((item) => item.id)).toEqual([null, "import#1", "nested#1.1"]);
    expect(navigation.goTo("import#2")).toBeFalse();
    expect(navigation.goTo("import#1")).toBeTrue();
    expect(navigation.getSnapshot().selected).toBe("instance:local#1");
    navigation.goTo(null);
    expect(navigation.getSnapshot().selected).toBe("scope:import#1");
    navigation.open("import#2");
    expect(navigation.getSnapshot().selected).toBeNull();
    navigation.goTo(null);
    navigation.open("import#1");
    navigation.open("nested#1.1");
    expect(navigation.getSnapshot().selected).toBe("instance:inside#1");
    expect(JSON.stringify(scopes)).toBe(before);
  });

  test("refresh retains valid scopes and returns to the nearest surviving ancestor", () => {
    const navigation = new WorkflowNavigation();
    const scopes = [{ id: "a", title: "A", parent: null }, { id: "b", title: "B", parent: "a" }];
    navigation.setScopes(scopes, "Root");
    navigation.open("a"); navigation.open("b");
    navigation.setScopes(scopes, "Renamed");
    expect(navigation.getSnapshot().scope).toBe("b");
    expect(navigation.getSnapshot().breadcrumbs[0].title).toBe("Renamed");
    navigation.setScopes(scopes.slice(0, 1), "Root");
    expect(navigation.getSnapshot().scope).toBe("a");
    navigation.setScopes([], "Legacy flat view");
    expect(navigation.getSnapshot()).toEqual({ scope: null, breadcrumbs: [{ id: null, title: "Legacy flat view" }], selected: null });
  });
});
