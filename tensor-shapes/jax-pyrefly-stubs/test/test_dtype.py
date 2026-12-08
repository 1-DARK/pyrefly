# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import Any, assert_type, TYPE_CHECKING

import jax
import jax.numpy as jnp
import numpy as np
from shape_extensions import assert_raises, assert_shape, IntTuple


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


def test_unary_and_structural_dtype_preservation() -> None:
    xf = jnp.ones((2, 3), dtype=jnp.float32)
    xi = jnp.ones((2, 3), dtype=jnp.int32)
    xb = jnp.ones((2, 3), dtype=jnp.bool_)

    # Elementwise unary ops that always preserve input dtype.
    assert_type(jnp.negative(xf), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(jnp.positive(xi), jax.Array[[2, 3], np.dtype[np.int32]])
    assert_type(jnp.conj(xf), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(jnp.sign(xi), jax.Array[[2, 3], np.dtype[np.int32]])
    assert_type(jnp.floor(xf), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(jnp.ceil(xi), jax.Array[[2, 3], np.dtype[np.int32]])
    assert_type(jnp.trunc(xf), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(jnp.round(xf), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(jnp.bitwise_not(xb), jax.Array[[2, 3], np.dtype[np.bool_]])
    assert_type(jnp.invert(xi), jax.Array[[2, 3], np.dtype[np.int32]])
    assert_type(jnp.nan_to_num(xf), jax.Array[[2, 3], np.dtype[np.float32]])
    assert jnp.negative(xf).dtype == np.dtype(np.float32)
    assert jnp.bitwise_not(xb).dtype == np.dtype(np.bool_)

    # Structural ops that preserve input dtype.
    assert_type(jnp.tril(xi), jax.Array[[2, 3], np.dtype[np.int32]])
    assert_type(jnp.triu(xf), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(jnp.diag(xi), jax.Array[[2], np.dtype[np.int32]])
    assert_type(jnp.ravel(xf), jax.Array[[6], np.dtype[np.float32]])
    assert_type(jnp.matrix_transpose(xf), jax.Array[[3, 2], np.dtype[np.float32]])
    assert_type(jnp.fliplr(xi), jax.Array[[2, 3], np.dtype[np.int32]])
    assert_type(jnp.flipud(xi), jax.Array[[2, 3], np.dtype[np.int32]])
    assert_shape(jnp.tril(xi).shape, (2, 3))
    assert jnp.tril(xi).dtype == np.dtype(np.int32)

    # jax.nn unary ops that always preserve input dtype.
    assert_type(jax.nn.relu(xi), jax.Array[[2, 3], np.dtype[np.int32]])
    assert_type(jax.nn.relu(xf), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(jax.nn.identity(xb), jax.Array[[2, 3], np.dtype[np.bool_]])
    assert jax.nn.relu(xi).dtype == np.dtype(np.int32)

    # jax.lax strict unary ops preserve dtype; comparisons return bool_.
    assert_type(jax.lax.sin(xf), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(jax.lax.exp(xf), jax.Array[[2, 3], np.dtype[np.float32]])
    assert_type(jax.lax.neg(xi), jax.Array[[2, 3], np.dtype[np.int32]])
    assert_type(jax.lax.is_finite(xf), jax.Array[[2, 3], np.dtype[np.bool_]])
    assert_type(jax.lax.lt(xf, xf), jax.Array[[2, 3], np.dtype[np.bool_]])
    assert jax.lax.sin(xf).dtype == np.dtype(np.float32)
    assert jax.lax.is_finite(xf).dtype == np.dtype(np.bool_)


def test_fixed_output_dtype_functions() -> None:
    xf = jnp.ones((2, 3), dtype=jnp.float32)
    xi = jnp.ones((2, 3), dtype=jnp.int32)

    # Window functions -> floating.
    w = jnp.hanning(4)
    assert_type(w, jax.Array[[4], np.dtype[np.floating]])
    assert_shape(w.shape, (4,))
    assert np.issubdtype(w.dtype, np.floating)

    # Boolean / comparison functions -> bool_.
    assert_type(jnp.all(xf), jax.Array[[], np.dtype[np.bool_]])
    assert_type(jnp.any(xf, axis=1), jax.Array[[2], np.dtype[np.bool_]])
    assert_type(jnp.equal(xf, xf), jax.Array[[2, 3], np.dtype[np.bool_]])
    assert_type(jnp.isnan(xf), jax.Array[[2, 3], np.dtype[np.bool_]])
    assert_type(jnp.signbit(xf), jax.Array[[2, 3], np.dtype[np.bool_]])
    assert_type(jnp.logical_not(xi), jax.Array[[2, 3], np.dtype[np.bool_]])
    assert_type(jnp.allclose(xf, xf), jax.Array[[], np.dtype[np.bool_]])
    assert jnp.isnan(xf).dtype == np.dtype(np.bool_)

    # Index / count functions -> integer (with dtype / non-int fill_value overrides).
    assert_type(jnp.argmax(xf, axis=1), jax.Array[[2], np.dtype[np.integer]])
    assert_type(jnp.argmin(xf, axis=0), jax.Array[[3], np.dtype[np.integer]])
    assert_type(jnp.argsort(xf), jax.Array[[2, 3], np.dtype[np.integer]])
    argsort_f32 = jnp.argsort(xf, dtype=jnp.float32)
    assert_type(argsort_f32, jax.Array[[2, 3], np.dtype[np.float32]])
    assert argsort_f32.dtype == np.dtype(np.float32)
    assert_type(jnp.count_nonzero(xi), jax.Array[[], np.dtype[np.integer]])
    assert np.issubdtype(jnp.argmax(xf, axis=1).dtype, np.integer)
    assert np.issubdtype(jnp.count_nonzero(xi).dtype, np.integer)

    nz_int = jnp.nonzero(xi, size=3, fill_value=0)
    assert_type(nz_int, tuple[jax.Array[[3], np.dtype[np.integer]], ...])
    assert np.issubdtype(nz_int[0].dtype, np.integer)
    nz_float = jnp.nonzero(xi, size=3, fill_value=0.5)
    assert_type(nz_float, tuple[jax.Array[IntTuple], ...])
    assert np.issubdtype(nz_float[0].dtype, np.floating)

    fnz_float = jnp.flatnonzero(xi, size=3, fill_value=0.5)
    assert_type(fnz_float, jax.Array[IntTuple])
    assert np.issubdtype(fnz_float.dtype, np.floating)

    aw_float = jnp.argwhere(xi, size=3, fill_value=0.5)
    assert_type(aw_float, jax.Array[IntTuple])
    assert np.issubdtype(aw_float.dtype, np.floating)

    # uint8 bit functions.
    assert_type(jnp.bitwise_count(xi), jax.Array[[2, 3], np.dtype[np.uint8]])
    assert jnp.bitwise_count(xi).dtype == np.dtype(np.uint8)
    packed = jnp.packbits(jnp.ones((2, 8), dtype=jnp.uint8), axis=-1)
    assert_type(packed, jax.Array[[2, 1], np.dtype[np.uint8]])
    assert packed.dtype == np.dtype(np.uint8)

    # FFT functions.
    spec = jnp.fft.fft(xf)
    assert_type(spec, jax.Array[[2, 3], np.dtype[np.complexfloating]])
    assert np.issubdtype(spec.dtype, np.complexfloating)
    back = jnp.fft.irfft(jnp.fft.rfft(xf))
    assert_type(back, jax.Array[[2, 2], np.dtype[np.floating]])
    assert np.issubdtype(back.dtype, np.floating)
    rfftn_empty = jnp.fft.rfftn(xi, axes=())
    assert_type(rfftn_empty, jax.Array[[2, 3]])
    assert np.issubdtype(rfftn_empty.dtype, np.floating)
    irfftn_empty = jnp.fft.irfftn(xi, axes=())
    assert_type(irfftn_empty, jax.Array[[2, 3]])
    assert np.issubdtype(irfftn_empty.dtype, np.complexfloating)
    shifted = jnp.fft.fftshift(xf)
    assert_type(shifted, jax.Array[[2, 3], np.dtype[np.float32]])
    assert shifted.dtype == np.dtype(np.float32)


def test_typed_arraylike_scalar_constraints() -> None:
    # NumPy scalars preserve their exact dtype through TypedArrayLike.
    neg_scalar = jnp.negative(np.float32(1.0))
    assert_type(neg_scalar, jax.Array[[], np.dtype[np.float32]])
    assert_shape(neg_scalar.shape, ())
    assert neg_scalar.dtype == np.dtype(np.float32)

    # Real-only and int-only ops accept matching Python scalars and reject invalid ones.
    assert_type(jnp.floor(1.5), jax.Array[[]])
    assert_type(jnp.signbit(1.5), jax.Array[[], np.dtype[np.bool_]])
    assert_type(jnp.bitwise_not(1), jax.Array[[]])

    xc = jnp.ones((2,), dtype=jnp.complex64)
    xf = jnp.ones((2,), dtype=jnp.float32)
    with assert_raises(TypeError):
        jnp.floor(1j)  # E: not assignable
    with assert_raises(TypeError):
        jnp.floor(xc)  # E: not assignable
    with assert_raises(ValueError):
        jnp.signbit(1j)  # E: not assignable
    with assert_raises(ValueError):
        jnp.signbit(xc)  # E: not assignable
    with assert_raises(TypeError):
        jnp.bitwise_not(1.5)  # E: not assignable
    with assert_raises(TypeError):
        jnp.bitwise_not(xf)  # E: not assignable
    with assert_raises(TypeError):
        jnp.bitwise_count(1.5)  # E: not assignable

    # jax.lax unary ops reject unsupported array/NumPy-scalar dtypes.
    xi = jnp.ones((2,), dtype=jnp.int32)
    xb = jnp.ones((2,), dtype=jnp.bool_)
    assert_type(jax.lax.conj(xf), jax.Array[[2], np.dtype[np.complexfloating]])
    assert np.issubdtype(jax.lax.conj(xf).dtype, np.complexfloating)
    with assert_raises(TypeError):
        jax.lax.sin(xi)  # E: not assignable
    with assert_raises(TypeError):
        jax.lax.sin(xb)  # E: not assignable
    with assert_raises(TypeError):
        jax.lax.sin(np.int32(1))  # E: not assignable
    with assert_raises(TypeError):
        jax.lax.floor(xi)  # E: not assignable
    with assert_raises(TypeError):
        jax.lax.floor(xc)  # E: not assignable
    with assert_raises(TypeError):
        jax.lax.is_finite(xi)  # E: not assignable
    with assert_raises(TypeError):
        jax.lax.clz(xf)  # E: not assignable
    with assert_raises(TypeError):
        jax.lax.clz(xb)  # E: not assignable
    with assert_raises(TypeError):
        jax.lax.neg(xb)  # E: not assignable
    with assert_raises(TypeError):
        jax.lax.conj(xi)  # E: not assignable

    # nn.relu promotes bool to integer; jnp.{negative,sign,round,around} reject bool.
    relu_bool = jax.nn.relu(xb)
    assert_type(relu_bool, jax.Array[[2], np.dtype[np.integer]])
    assert np.issubdtype(relu_bool.dtype, np.integer)
    assert_type(jax.nn.relu(True), jax.Array[[], np.dtype[np.integer]])
    with assert_raises(TypeError):
        jnp.negative(xb)  # E: not assignable
    with assert_raises(TypeError):
        jnp.sign(xb)  # E: not assignable
    with assert_raises(ValueError):
        jnp.round(xb)  # E: not assignable
    with assert_raises(ValueError):
        jnp.around(xb)  # E: not assignable
