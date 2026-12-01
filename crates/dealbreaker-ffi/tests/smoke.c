#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "dealbreaker.h"

static void test_presets_and_freecell(void) {
    char *presets = dealbreaker_presets();
    assert(presets != NULL);
    assert(strstr(presets, "freecell") != NULL);
    dealbreaker_string_free(presets);

    DealbreakerSolver *solver = dealbreaker_solver_from_preset("freecell");
    assert(solver != NULL);

    char *rules = dealbreaker_solver_rules(solver);
    assert(rules != NULL);
    DealbreakerSolver *roundtrip = dealbreaker_solver_new(rules);
    assert(roundtrip != NULL);
    dealbreaker_solver_free(roundtrip);
    dealbreaker_string_free(rules);

    char *deal = dealbreaker_solver_deal_microsoft(solver, 1);
    assert(deal != NULL);
    assert(dealbreaker_solver_validate(solver, deal) == 0);
    assert(dealbreaker_solver_is_won(solver, deal) == 0);
    assert(dealbreaker_solver_score(solver, deal) == -1);

    char *res = dealbreaker_solver_solve(solver, deal, "{\"max_states\":200000}", NULL);
    assert(res != NULL);
    assert(strstr(res, "\"solved\"") != NULL);

    char *hint = dealbreaker_solver_hint(solver, deal, "{\"samples\":1}", NULL);
    assert(hint != NULL);
    assert(strstr(hint, "\"step\"") != NULL);

    char *grade = dealbreaker_solver_grade(solver, deal, "{\"playouts\":4}", NULL);
    assert(grade != NULL);
    assert(strstr(grade, "\"solvable\"") != NULL);
    dealbreaker_string_free(grade);

    char *found = dealbreaker_solver_find_deal(solver, "{\"start_seed\":1,\"max_attempts\":5}", NULL);
    assert(found != NULL);
    assert(strstr(found, "\"seed\":1") != NULL);
    dealbreaker_string_free(found);

    char *ac = dealbreaker_solver_autocomplete(solver, deal);
    assert(ac != NULL);
    assert(strstr(ac, "\"completes_game\"") != NULL);
    dealbreaker_string_free(ac);

    char *formatted = dealbreaker_format_step("{\"type\":\"deal\"}");
    assert(formatted != NULL);
    assert(strlen(formatted) > 0);
    dealbreaker_string_free(formatted);

    DealbreakerSolver *kl3 = dealbreaker_solver_from_preset_with("klondike", "{\"stock\":{\"count\":3}}");
    assert(kl3 != NULL);
    dealbreaker_solver_free(kl3);

    /* Cancellation lifecycle */
    DealbreakerCancel *cancel = dealbreaker_cancel_new();
    assert(cancel != NULL);
    dealbreaker_cancel_trigger(cancel);
    char *cancelled = dealbreaker_solver_solve(solver, deal, NULL, cancel);
    assert(cancelled != NULL);
    assert(strstr(cancelled, "\"gave-up\"") != NULL);
    dealbreaker_cancel_free(cancel);

    dealbreaker_string_free(cancelled);
    dealbreaker_string_free(hint);
    dealbreaker_string_free(res);
    dealbreaker_string_free(deal);
    dealbreaker_solver_free(solver);
}

static void test_migrate_rules(void) {
    const char *v1_json =
        "{"
        "\"name\":\"Smoke Migrated\","
        "\"groups\":["
        "{\"name\":\"stock\",\"kind\":\"stock\"},"
        "{\"name\":\"waste\",\"kind\":\"waste\"},"
        "{\"name\":\"foundation\",\"kind\":\"foundation\",\"count\":4,\"accept_when_stock_empty\":true},"
        "{\"name\":\"tableau\",\"kind\":\"tableau\",\"count\":4}"
        "],"
        "\"stock\":{\"to\":\"waste\",\"only_when_empty\":true},"
        "\"deal\":[{\"to\":\"tableau\",\"count\":7},{\"to\":\"stock\",\"rest\":true,\"face_up\":false}]"
        "}";

    char *v2_json = dealbreaker_migrate_rules(v1_json);
    assert(v2_json != NULL);
    assert(strstr(v2_json, "accept_when_stock_empty") == NULL);
    assert(strstr(v2_json, "only_when_empty") == NULL);
    assert(strstr(v2_json, "can_accept_if") != NULL);
    assert(strstr(v2_json, "can_deal_if") != NULL);

    DealbreakerSolver *migrated = dealbreaker_solver_new(v2_json);
    assert(migrated != NULL);
    char *deal = dealbreaker_solver_deal(migrated, 42);
    assert(deal != NULL);
    assert(dealbreaker_solver_validate(migrated, deal) == 0);
    dealbreaker_string_free(deal);
    dealbreaker_solver_free(migrated);
    dealbreaker_string_free(v2_json);

    assert(dealbreaker_migrate_rules("[1,2,3]") == NULL);
    assert(dealbreaker_last_error() != NULL);
}

static void test_errors_and_null_safety(void) {
    const char *err = NULL;

    /* Invalid preset */
    assert(dealbreaker_solver_from_preset("no-such-preset") == NULL);
    err = dealbreaker_last_error();
    assert(err != NULL && strstr(err, "no preset") != NULL);

    /* Structured RulesError JSON Pointer path */
    assert(dealbreaker_solver_new("{\"name\":\"Bad\",\"groups\":[{\"name\":\"cell\",\"kind\":\"cell\",\"count\":0}]}") == NULL);
    err = dealbreaker_last_error();
    assert(err != NULL && strstr(err, "/groups/0/count") != NULL);

    /* NULL pointer arguments fail cleanly with last_error */
    assert(dealbreaker_solver_new(NULL) == NULL);
    err = dealbreaker_last_error();
    assert(err != NULL && strstr(err, "NULL") != NULL);

    assert(dealbreaker_solver_from_preset(NULL) == NULL);
    err = dealbreaker_last_error();
    assert(err != NULL && strstr(err, "NULL") != NULL);

    assert(dealbreaker_solver_from_preset_with("klondike", NULL) == NULL);
    err = dealbreaker_last_error();
    assert(err != NULL && strstr(err, "NULL") != NULL);

    assert(dealbreaker_migrate_rules(NULL) == NULL);
    err = dealbreaker_last_error();
    assert(err != NULL && strstr(err, "NULL") != NULL);

    assert(dealbreaker_format_step(NULL) == NULL);
    err = dealbreaker_last_error();
    assert(err != NULL && strstr(err, "NULL") != NULL);

    assert(dealbreaker_format_step("{\"type\":\"invalid\"}") == NULL);
    assert(dealbreaker_last_error() != NULL);

    assert(dealbreaker_solver_rules(NULL) == NULL);
    assert(dealbreaker_last_error() != NULL);
    assert(dealbreaker_solver_deal(NULL, 1) == NULL);
    assert(dealbreaker_last_error() != NULL);
    assert(dealbreaker_solver_validate(NULL, "{}") == -1);
    assert(dealbreaker_last_error() != NULL);
    assert(dealbreaker_solver_is_won(NULL, "{}") == -1);
    assert(dealbreaker_last_error() != NULL);
    assert(dealbreaker_solver_score(NULL, "{}") == -2);
    assert(dealbreaker_last_error() != NULL);

    /* Freeing / triggering NULL pointers are safe no-ops */
    dealbreaker_string_free(NULL);
    dealbreaker_cancel_trigger(NULL);
    dealbreaker_cancel_free(NULL);
    dealbreaker_solver_free(NULL);
}

int main(void) {
    test_presets_and_freecell();
    test_migrate_rules();
    test_errors_and_null_safety();
    printf("C ABI smoke test passed!\n");
    return 0;
}
