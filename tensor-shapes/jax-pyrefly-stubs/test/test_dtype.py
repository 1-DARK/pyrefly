# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import Any, assert_type, TYPE_CHECKING

import jax
import jax.numpy as jnp
import numpy as np
from shape_extensions import assert_shape, IntTuple


def check_array_dtype_covariance(
    floats: jax.Array[[2, 3], np.dtype[np.float32]],
    ints: jax.Array[[2, 3], np.dtype[np.int32]],
) -> None:
    widened_float: jax.Array[[2, 3], np.dtype[np.floating]] = floats
    assert_type(widened_float, jax.Array[[2, 3], np.dtype[np.floating]])

    widened_inexact: jax.Array[[2, 3], np.dtype[np.inexact]] = floats
    assert_type(widened_inexact, jax.Array[[2, 3], np.dtype[np.inexact]])

    widened_int: jax.Array[[2, 3], np.dtype[np.integer]] = ints
    assert_type(widened_int, jax.Array[[2, 3], np.dtype[np.integer]])

    # Shape-only annotations remain compatible with dtype-annotated arrays,
    # and default `arr.dtype` to `np.dtype[Any]`.
    untyped_dtype: jax.Array[[2, 3]] = floats
    assert_type(untyped_dtype, jax.Array[[2, 3]])
    assert_type(untyped_dtype.dtype, np.dtype[Any])


def check_incompatible_dtypes_rejected(
    ints: jax.Array[[2, 3], np.dtype[np.int32]],
    floats: jax.Array[[2, 3], np.dtype[np.float32]],
) -> None:
    if TYPE_CHECKING:
        _bad_float: jax.Array[[2, 3], np.dtype[np.floating]] = (
            ints  # E: is not assignable
        )
        _bad_int: jax.Array[[2, 3], np.dtype[np.integer]] = (
            floats  # E: is not assignable
        )
        _bad_exact: jax.Array[[2, 3], np.dtype[np.float64]] = (
            floats  # E: is not assignable
        )
        _bad_bound: jax.Array[[2, 3], int]  # E: is not assignable to upper bound
        del _bad_float, _bad_int, _bad_exact


def test_creation_default_dtype_kinds() -> None:
    z = jnp.zeros((2, 3))
    assert_shape(z.shape, (2, 3))
    assert_type(z, jax.Array[[2, 3], np.dtype[np.floating]])
    assert_type(z.dtype, np.dtype[np.floating])
    assert np.issubdtype(z.dtype, np.floating)

    z1 = jnp.zeros(4)
    assert_shape(z1.shape, (4,))
    assert_type(z1.dtype, np.dtype[np.floating])
    assert np.issubdtype(z1.dtype, np.floating)

    o = jnp.ones((2, 3))
    assert_shape(o.shape, (2, 3))
    assert_type(o.dtype, np.dtype[np.floating])
    assert np.issubdtype(o.dtype, np.floating)

    e = jnp.empty((2, 3))
    assert_shape(e.shape, (2, 3))
    assert_type(e.dtype, np.dtype[np.floating])
    assert np.issubdtype(e.dtype, np.floating)

    ey = jnp.eye(3)
    assert_shape(ey.shape, (3, 3))
    assert_type(ey.dtype, np.dtype[np.floating])
    assert np.issubdtype(ey.dtype, np.floating)

    ey_rect = jnp.eye(2, 4)
    assert_shape(ey_rect.shape, (2, 4))
    assert_type(ey_rect.dtype, np.dtype[np.floating])
    assert np.issubdtype(ey_rect.dtype, np.floating)

    ident = jnp.identity(3)
    assert_shape(ident.shape, (3, 3))
    assert_type(ident.dtype, np.dtype[np.floating])
    assert np.issubdtype(ident.dtype, np.floating)

    ar = jnp.arange(5)
    assert_shape(ar.shape, (5,))
    assert_type(ar.dtype, np.dtype[np.integer])
    assert np.issubdtype(ar.dtype, np.integer)

    ar2 = jnp.arange(1, 6, 2)
    assert_shape(ar2.shape, (3,))
    assert_type(ar2.dtype, np.dtype[np.integer])
    assert np.issubdtype(ar2.dtype, np.integer)


def test_creation_explicit_dtypes() -> None:
    a = jnp.zeros((2, 3), dtype=jnp.int32)
    assert_shape(a.shape, (2, 3))
    assert_type(a, jax.Array[[2, 3], np.dtype[np.int32]])
    assert_type(a.dtype, np.dtype[np.int32])
    assert a.dtype == np.dtype(np.int32)

    b = jnp.ones(4, dtype=np.float32)
    assert_shape(b.shape, (4,))
    assert_type(b, jax.Array[[4], np.dtype[np.float32]])
    assert b.dtype == np.dtype(np.float32)

    c = jnp.empty((2, 2), dtype=np.dtype(np.bool_))
    assert_shape(c.shape, (2, 2))
    assert_type(c, jax.Array[[2, 2], np.dtype[np.bool_]])
    assert c.dtype == np.dtype(np.bool_)

    d = jnp.full((3, 4), 7, dtype=jnp.int16)
    assert_shape(d.shape, (3, 4))
    assert_type(d, jax.Array[[3, 4], np.dtype[np.int16]])
    assert d.dtype == np.dtype(np.int16)

    ey_kw = jnp.eye(3, dtype=jnp.int32)
    assert_shape(ey_kw.shape, (3, 3))
    assert_type(ey_kw, jax.Array[[3, 3], np.dtype[np.int32]])
    assert ey_kw.dtype == np.dtype(np.int32)

    ey_pos = jnp.eye(3, None, 0, jnp.bool_)
    assert_shape(ey_pos.shape, (3, 3))
    assert_type(ey_pos, jax.Array[[3, 3], np.dtype[np.bool_]])
    assert ey_pos.dtype == np.dtype(np.bool_)

    ident = jnp.identity(4, dtype=jnp.int32)
    assert_shape(ident.shape, (4, 4))
    assert_type(ident, jax.Array[[4, 4], np.dtype[np.int32]])
    assert ident.dtype == np.dtype(np.int32)

    ar = jnp.arange(5, dtype=jnp.float32)
    assert_shape(ar.shape, (5,))
    assert_type(ar, jax.Array[[5], np.dtype[np.float32]])
    assert ar.dtype == np.dtype(np.float32)

    # Gradual fallback for string and builtin-type dtypes.
    grad_str = jnp.zeros((2, 3), dtype="float32")
    assert_shape(grad_str.shape, (2, 3))
    assert_type(grad_str.dtype, np.dtype[Any])
    assert grad_str.dtype == np.dtype(np.float32)

    grad_builtin = jnp.ones(3, dtype=int)
    assert_shape(grad_builtin.shape, (3,))
    assert_type(grad_builtin.dtype, np.dtype[Any])
    assert np.issubdtype(grad_builtin.dtype, np.integer)


def test_extended_and_kind_scalar_types() -> None:
    bf = jnp.zeros((2, 3), dtype=jnp.bfloat16)
    assert_shape(bf.shape, (2, 3))
    widened_bf: jax.Array[[2, 3], np.dtype[np.floating]] = bf
    assert_shape(widened_bf.shape, (2, 3))
    assert bf.dtype == jnp.bfloat16.dtype

    # x64-dependent aliases resolve to general kinds.
    ai = jnp.zeros((2,), dtype=jnp.int_)
    assert_type(ai, jax.Array[[2], np.dtype[np.signedinteger]])
    assert_shape(ai.shape, (2,))
    assert np.issubdtype(ai.dtype, np.signedinteger)

    au = jnp.zeros((2,), dtype=jnp.uint)
    assert_type(au, jax.Array[[2], np.dtype[np.unsignedinteger]])
    assert_shape(au.shape, (2,))
    assert np.issubdtype(au.dtype, np.unsignedinteger)

    af = jnp.zeros((2,), dtype=jnp.float_)
    assert_type(af, jax.Array[[2], np.dtype[np.floating]])
    assert_shape(af.shape, (2,))
    assert np.issubdtype(af.dtype, np.floating)

    ac = jnp.zeros((2,), dtype=jnp.complex_)
    assert_type(ac, jax.Array[[2], np.dtype[np.complexfloating]])
    assert_shape(ac.shape, (2,))
    assert np.issubdtype(ac.dtype, np.complexfloating)


def test_array_asarray_copy_and_like_preserve_dtype() -> None:
    src = jnp.ones((2, 3), dtype=jnp.int32)
    assert_shape(src.shape, (2, 3))

    arr = jnp.array(src)
    assert_type(arr, jax.Array[[2, 3], np.dtype[np.int32]])
    assert_shape(arr.shape, (2, 3))
    assert arr.dtype == np.dtype(np.int32)

    cast_arr = jnp.array(src, dtype=jnp.float32)
    assert_type(cast_arr, jax.Array[[2, 3], np.dtype[np.float32]])
    assert_shape(cast_arr.shape, (2, 3))
    assert cast_arr.dtype == np.dtype(np.float32)

    asarr = jnp.asarray(src)
    assert_type(asarr, jax.Array[[2, 3], np.dtype[np.int32]])
    assert_shape(asarr.shape, (2, 3))

    copied = jnp.copy(src)
    assert_type(copied, jax.Array[[2, 3], np.dtype[np.int32]])
    assert_shape(copied.shape, (2, 3))

    zl = jnp.zeros_like(src)
    assert_type(zl, jax.Array[[2, 3], np.dtype[np.int32]])
    assert_shape(zl.shape, (2, 3))

    zl_cast = jnp.zeros_like(src, dtype=jnp.float32)
    assert_type(zl_cast, jax.Array[[2, 3], np.dtype[np.float32]])
    assert_shape(zl_cast.shape, (2, 3))

    ol = jnp.ones_like(src)
    assert_type(ol, jax.Array[[2, 3], np.dtype[np.int32]])
    assert_shape(ol.shape, (2, 3))

    el = jnp.empty_like(src)
    assert_type(el, jax.Array[[2, 3], np.dtype[np.int32]])
    assert_shape(el.shape, (2, 3))

    fl = jnp.full_like(src, 5)
    assert_type(fl, jax.Array[[2, 3], np.dtype[np.int32]])
    assert_shape(fl.shape, (2, 3))


def test_array_methods_preserve_and_transform_dtype() -> None:
    x = jnp.ones((2, 3), dtype=jnp.float32)
    assert_shape(x.shape, (2, 3))

    # Structural and view methods preserve dtype.
    assert_type(x.T, jax.Array[[3, 2], np.dtype[np.float32]])
    assert_type(x.mT, jax.Array[[3, 2], np.dtype[np.float32]])
    assert_type(x.reshape(3, 2), jax.Array[[3, 2], np.dtype[np.float32]])
    assert_type(x.transpose((1, 0)), jax.Array[[3, 2], np.dtype[np.float32]])
    assert_type(x.ravel(), jax.Array[[6], np.dtype[np.float32]])
    assert_type(x.flatten(), jax.Array[[6], np.dtype[np.float32]])
    assert_type(x.swapaxes(0, 1), jax.Array[[3, 2], np.dtype[np.float32]])
    assert_type(x.copy(), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(-x, jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(x[0], jax.Array[[3], np.dtype[np.float32]])
    assert_type(next(iter(x)), jax.Array[[3], np.dtype[np.float32]])
    assert_type(x.sort(), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(x.max(axis=1), jax.Array[[2], np.dtype[np.float32]])
    assert_type(x.min(axis=0), jax.Array[[3], np.dtype[np.float32]])
    assert_type(x.at[0].set(2.0), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(x.at[0].get(), jax.Array[[3], np.dtype[np.float32]])
    assert_shape(x.T.shape, (3, 2))
    assert_shape(x.reshape(3, 2).shape, (3, 2))

    # Casts update dtype.
    xi = x.astype(jnp.int32)
    assert_type(xi, jax.Array[[2, 3], np.dtype[np.int32]])
    assert_shape(xi.shape, (2, 3))
    assert xi.dtype == np.dtype(np.int32)

    xi_np = x.astype(np.int16)
    assert_type(xi_np, jax.Array[[2, 3], np.dtype[np.int16]])
    assert xi_np.dtype == np.dtype(np.int16)

    xi_grad = x.astype("int32")
    assert_type(xi_grad, jax.Array[[2, 3]])
    assert xi_grad.dtype == np.dtype(np.int32)

    xv = x.view(jnp.int32)
    assert_type(xv, jax.Array[IntTuple, np.dtype[np.int32]])
    assert xv.dtype == np.dtype(np.int32)

    np_arr = x.__array__()
    assert_type(np_arr, np.ndarray[[2, 3], np.dtype[np.float32]])
    assert np_arr.dtype == np.dtype(np.float32)

    # Comparisons and boolean reductions produce bool_.
    cmp = x > 0.0
    assert_type(cmp, jax.Array[[2, 3], np.dtype[np.bool_]])
    assert_shape(cmp.shape, (2, 3))
    assert cmp.dtype == np.dtype(np.bool_)

    assert_type(cmp.all(), jax.Array[[], np.dtype[np.bool_]])
    assert_type(cmp.any(axis=1), jax.Array[[2], np.dtype[np.bool_]])
    assert cmp.all().dtype == np.dtype(np.bool_)

    # Index-returning methods produce general integer kind.
    assert_type(x.argmax(axis=1), jax.Array[[2], np.dtype[np.integer]])
    assert_type(x.argmin(axis=0), jax.Array[[3], np.dtype[np.integer]])
    assert_type(x.argsort(axis=-1), jax.Array[[2, 3], np.dtype[np.integer]])
    assert np.issubdtype(x.argmax(axis=1).dtype, np.integer)
    assert np.issubdtype(x.argsort(axis=-1).dtype, np.integer)

    # Indexed division promotes integers to inexact.
    div_int = xi.at[0].divide(2)
    assert_type(div_int, jax.Array[[2, 3], np.dtype[np.inexact]])
    assert_shape(div_int.shape, (2, 3))
    assert np.issubdtype(div_int.dtype, np.inexact)

    div_float = x.at[0].divide(2.0)
    assert_type(div_float, jax.Array[[2, 3], np.dtype[np.inexact]])
    assert_shape(div_float.shape, (2, 3))
    assert np.issubdtype(div_float.dtype, np.inexact)


def test_lax_scan_with_gradual_and_typed_carry() -> None:
    def step_gradual(
        carry: jax.Array[[3]], x: jax.Array[[4]]
    ) -> tuple[jax.Array[[3]], jax.Array[[2]]]:
        return carry, jnp.zeros(2)

    def step_typed(
        carry: jax.Array[[3], np.dtype[np.floating]], x: jax.Array[[4]]
    ) -> tuple[jax.Array[[3], np.dtype[np.floating]], jax.Array[[2]]]:
        return carry, jnp.zeros(2)

    xs = jnp.ones((5, 4))
    init = jnp.zeros(3)

    carry_g, ys_g = jax.lax.scan(step_gradual, init, xs)
    assert_type(carry_g, jax.Array[[3]])
    assert_type(ys_g, jax.Array[[5, 2]])
    assert_shape(carry_g.shape, (3,))
    assert_shape(ys_g.shape, (5, 2))

    carry_t, ys_t = jax.lax.scan(step_typed, init, xs)
    assert_type(carry_t, jax.Array[[3], np.dtype[np.floating]])
    assert_type(ys_t, jax.Array[[5, 2]])
    assert_shape(carry_t.shape, (3,))
    assert_shape(ys_t.shape, (5, 2))
