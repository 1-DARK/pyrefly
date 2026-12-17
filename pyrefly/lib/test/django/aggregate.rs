/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use crate::django_testcase;
use crate::test::util::TestEnv;
use crate::testcase;

// https://github.com/pyrefly-org/pyrefly/issues/2052
django_testcase!(
    test_aggregate_output_field,
    r#"
from decimal import Decimal
from typing import assert_type
from django.db import models

class Entry(models.Model):
    number = models.IntegerField(default=0)

assert_type(
    Entry.objects.aggregate(total=models.Sum("number", output_field=models.IntegerField()))["total"],
    int | None,
)
assert_type(
    Entry.objects.all().aggregate(total=models.Sum("number", output_field=models.DecimalField()))["total"],
    Decimal | None,
)
assert_type(
    Entry.objects.aggregate(total=models.Sum("number", output_field=models.IntegerField(), default=0))["total"],
    int,
)
"#,
);

django_testcase!(
    test_aggregate_expression_types,
    r#"
from decimal import Decimal
from typing import Any, assert_type
from django.db import models

class Entry(models.Model):
    number = models.IntegerField()
    price = models.DecimalField(max_digits=8, decimal_places=2)

total = models.Sum("number")
assert_type(Entry.objects.aggregate(total=total)["total"], int | None)
assert_type(Entry.objects.aggregate(models.Sum("number")), dict[str, Any])
assert_type(Entry.objects.aggregate(models.Sum("number"), n=models.Count("*")), dict[str, Any])
assert_type(Entry.objects.aggregate(n=models.Count("*"))["n"], int)
assert_type(Entry.objects.aggregate(mean=models.Avg("number"))["mean"], float | None)
result = Entry.objects.aggregate(total=models.Sum("price"), n=models.Count("*"))
assert_type(result["total"], Decimal | None)
assert_type(result["n"], int)
assert_type(result["n"] + 1, int)
assert_type(Entry.objects.aggregate(total=models.Sum("number", default=None))["total"], int | None)
assert_type(Entry.objects.aggregate(total=models.Sum("price", default=Decimal(0)))["total"], Decimal)
assert_type(
    Entry.objects.annotate(copy=models.F("number")).aggregate(total=models.Sum("copy"))["total"],
    int | None,
)
assert_type(Entry.objects.values("number").aggregate(total=models.Sum("number"))["total"], int | None)
# values() replaces the annotated model row, so annotation references remain unresolved.
assert_type(
    Entry.objects.annotate(copy=models.F("number")).values("copy").aggregate(total=models.Sum("copy")),
    dict[str, Any],
)

assert_type(Entry.objects.aggregate(), dict[str, Any])
assert_type(Entry.objects.aggregate(total=models.Sum("missing")), dict[str, Any])
assert_type(Entry.objects.aggregate(total=models.Sum(models.F("number") + models.F("number"))), dict[str, Any])
assert_type(Entry.objects.aggregate(total=models.Sum("missing"), n=models.Count("*")), dict[str, Any])
def dynamic(args: list[models.Sum], kwargs: dict[str, models.Sum]) -> None:
    assert_type(Entry.objects.aggregate(*args, n=models.Count("*")), dict[str, Any])
    assert_type(Entry.objects.aggregate(**kwargs), dict[str, Any])
"#,
);

django_testcase!(
    test_aggregate_file_field,
    r#"
from typing import Any, assert_type
from django.db import models

class Document(models.Model):
    pdf = models.FileField(null=True)

# The stubs leave the stored filename type unspecified.
assert_type(Document.objects.aggregate(latest=models.Max("pdf"))["latest"], Any | None)

with_default = Document.objects.aggregate(latest=models.Max("pdf", default=""))
assert_type(with_default["latest"], Any)

document = Document.objects.annotate(filename=models.F("pdf"), latest=models.Max("pdf")).get()
assert_type(document.filename, Any | None)
assert_type(document.latest, Any | None)
"#,
);

django_testcase!(
    test_aggregate_custom_managers_and_querysets,
    r#"
from typing import Any, assert_type
from django.db import models

class EntryQuerySet(models.QuerySet["Entry"]):
    def total(self) -> dict[str, int | None]:
        result = self.aggregate(total=models.Sum("number"))
        assert_type(result["total"], int | None)
        return result

class EntryManager(models.Manager["Entry"]):
    def total(self) -> dict[str, int | None]:
        result = self.aggregate(total=models.Sum("number"))
        assert_type(result["total"], int | None)
        return result

class Other(models.Model):
    number = models.CharField(max_length=10)

class ConcreteManager(models.Manager[Other]):
    pass

class Entry(models.Model):
    number = models.IntegerField()
    objects = EntryManager()
    from_queryset = EntryQuerySet.as_manager()
    concrete = ConcreteManager()

assert_type(Entry.objects.aggregate(total=models.Sum("number"))["total"], int | None)
assert_type(Entry.from_queryset.aggregate(total=models.Sum("number"))["total"], int | None)
assert_type(Entry.concrete.aggregate(total=models.Sum("number"))["total"], int | None)

def check(qs: EntryQuerySet) -> None:
    assert_type(qs.aggregate(total=models.Sum("number"))["total"], int | None)
    aggregate = qs.aggregate
    assert_type(aggregate(total=models.Sum("number"))["total"], int | None)

class CustomQuerySet(models.QuerySet[Entry]):
    def aggregate(self, *args: Any, **kwargs: Any) -> dict[str, Any]:
        return {}

def custom(qs: CustomQuerySet) -> None:
    assert_type(qs.aggregate(total=models.Sum("number")), dict[str, Any])

class Unrelated:
    def aggregate(self, **kwargs: Any) -> str:
        return ""

assert_type(Unrelated().aggregate(total=models.Sum("number")), str)
"#,
);

testcase!(
    test_aggregate_preserves_checked_result,
    {
        let mut env = TestEnv::new();
        env.add(
            "django.db.models.expressions",
            r#"
class Value:
    def __init__(self, value: int) -> None: ...
"#,
        );
        env.add(
            "django.db.models.query",
            r#"
from typing import Any, overload
from django.db.models.expressions import Value

class QuerySet[Model, Row]:
    @overload
    def aggregate(self, *, total: Value) -> dict[str, str]: ...
    @overload
    def aggregate(self, *, n: Value) -> int: ...
    @overload
    def aggregate(self, *, precise: Value) -> dict[str, Any]: ...
    def aggregate(self, **kwargs: Any) -> Any: ...
"#,
        );
        env
    },
    r#"
from typing import assert_type
from django.db.models.expressions import Value
from django.db.models.query import QuerySet

qs = QuerySet[int, int]()
assert_type(qs.aggregate(total=Value(1)), dict[str, str])
assert_type(qs.aggregate(n=Value(1)), int)
assert_type(qs.aggregate(precise=Value(1))["precise"], int)
"#,
);
