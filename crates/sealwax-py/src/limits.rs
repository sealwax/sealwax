//! `Limits`: what processing a document may spend, and the options a document is opened with.

use std::time::Duration;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

/// What processing a document may spend, and for how long. Every bound is optional:
/// left out, it keeps its default, calibrated on real documents. `timeout` counts in seconds from
/// the call that opens the document, or from the call of a function given bytes.
#[pyclass(frozen, module = "sealwax")]
#[derive(Debug, Clone)]
pub(crate) struct Limits {
    bounds: pdf::Limits,
    timeout: Option<f64>,
}

#[pymethods]
impl Limits {
    #[new]
    #[pyo3(signature = (
        *,
        timeout=None,
        max_operators=None,
        max_shown_bytes=None,
        max_page_cost=None,
        max_image_pixels=None,
        max_mesh_bytes=None,
        max_code_range=None,
        max_stream_bytes=None,
        min_dash_period=None,
        max_annotations=None,
        max_render_pixels=None,
        max_render_bytes=None,
        max_unpacked_bytes=None,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        timeout: Option<f64>,
        max_operators: Option<u64>,
        max_shown_bytes: Option<u64>,
        max_page_cost: Option<u64>,
        max_image_pixels: Option<u64>,
        max_mesh_bytes: Option<u64>,
        max_code_range: Option<u64>,
        max_stream_bytes: Option<u64>,
        min_dash_period: Option<f64>,
        max_annotations: Option<u64>,
        max_render_pixels: Option<u64>,
        max_render_bytes: Option<u64>,
        max_unpacked_bytes: Option<u64>,
    ) -> PyResult<Self> {
        let mut bounds = pdf::Limits::default();
        let set = |field: &mut u64, value: Option<u64>| {
            if let Some(value) = value {
                *field = value;
            }
        };
        set(&mut bounds.max_operators, max_operators);
        set(&mut bounds.max_shown_bytes, max_shown_bytes);
        set(&mut bounds.max_page_cost, max_page_cost);
        set(&mut bounds.max_image_pixels, max_image_pixels);
        set(&mut bounds.max_mesh_bytes, max_mesh_bytes);
        set(&mut bounds.max_code_range, max_code_range);
        set(&mut bounds.max_stream_bytes, max_stream_bytes);
        set(&mut bounds.max_annotations, max_annotations);
        set(&mut bounds.max_render_pixels, max_render_pixels);
        set(&mut bounds.max_render_bytes, max_render_bytes);
        set(&mut bounds.max_unpacked_bytes, max_unpacked_bytes);
        if let Some(period) = min_dash_period {
            if !(period.is_finite() && period >= 0.0) {
                return Err(PyValueError::new_err(
                    "min_dash_period must be a finite number >= 0",
                ));
            }
            bounds.min_dash_period = period;
        }
        Ok(Self {
            bounds,
            timeout: checked_timeout(timeout)?,
        })
    }

    /// No bound at all but the timeout, if given: for documents the caller produced itself.
    #[staticmethod]
    #[pyo3(signature = (*, timeout=None))]
    fn unbounded(timeout: Option<f64>) -> PyResult<Self> {
        Ok(Self {
            bounds: pdf::Limits::unbounded(),
            timeout: checked_timeout(timeout)?,
        })
    }

    #[getter]
    fn timeout(&self) -> Option<f64> {
        self.timeout
    }

    #[getter]
    fn max_operators(&self) -> u64 {
        self.bounds.max_operators
    }

    #[getter]
    fn max_shown_bytes(&self) -> u64 {
        self.bounds.max_shown_bytes
    }

    #[getter]
    fn max_page_cost(&self) -> u64 {
        self.bounds.max_page_cost
    }

    #[getter]
    fn max_image_pixels(&self) -> u64 {
        self.bounds.max_image_pixels
    }

    #[getter]
    fn max_mesh_bytes(&self) -> u64 {
        self.bounds.max_mesh_bytes
    }

    #[getter]
    fn max_code_range(&self) -> u64 {
        self.bounds.max_code_range
    }

    #[getter]
    fn max_stream_bytes(&self) -> u64 {
        self.bounds.max_stream_bytes
    }

    #[getter]
    fn min_dash_period(&self) -> f64 {
        self.bounds.min_dash_period
    }

    #[getter]
    fn max_annotations(&self) -> u64 {
        self.bounds.max_annotations
    }

    #[getter]
    fn max_render_pixels(&self) -> u64 {
        self.bounds.max_render_pixels
    }

    #[getter]
    fn max_render_bytes(&self) -> u64 {
        self.bounds.max_render_bytes
    }

    #[getter]
    fn max_unpacked_bytes(&self) -> u64 {
        self.bounds.max_unpacked_bytes
    }

    /// What pickling needs to make the same limits again (`sealwax.isolated` hands them to a
    /// child process).
    fn __getnewargs_ex__<'py>(&self, py: Python<'py>) -> PyResult<((), Bound<'py, PyDict>)> {
        let kwargs = PyDict::new(py);
        kwargs.set_item("timeout", self.timeout)?;
        kwargs.set_item("max_operators", self.bounds.max_operators)?;
        kwargs.set_item("max_shown_bytes", self.bounds.max_shown_bytes)?;
        kwargs.set_item("max_page_cost", self.bounds.max_page_cost)?;
        kwargs.set_item("max_image_pixels", self.bounds.max_image_pixels)?;
        kwargs.set_item("max_mesh_bytes", self.bounds.max_mesh_bytes)?;
        kwargs.set_item("max_code_range", self.bounds.max_code_range)?;
        kwargs.set_item("max_stream_bytes", self.bounds.max_stream_bytes)?;
        kwargs.set_item("min_dash_period", self.bounds.min_dash_period)?;
        kwargs.set_item("max_annotations", self.bounds.max_annotations)?;
        kwargs.set_item("max_render_pixels", self.bounds.max_render_pixels)?;
        kwargs.set_item("max_render_bytes", self.bounds.max_render_bytes)?;
        kwargs.set_item("max_unpacked_bytes", self.bounds.max_unpacked_bytes)?;
        Ok(((), kwargs))
    }

    fn __eq__(&self, other: &Self) -> bool {
        self.bounds == other.bounds && self.timeout == other.timeout
    }

    fn __repr__(&self) -> String {
        format!(
            "Limits(timeout={:?}, max_operators={}, max_shown_bytes={}, max_page_cost={}, \
             max_image_pixels={}, max_mesh_bytes={}, max_code_range={}, max_stream_bytes={}, \
             min_dash_period={}, max_annotations={}, max_render_pixels={}, \
             max_render_bytes={}, max_unpacked_bytes={})",
            self.timeout,
            self.bounds.max_operators,
            self.bounds.max_shown_bytes,
            self.bounds.max_page_cost,
            self.bounds.max_image_pixels,
            self.bounds.max_mesh_bytes,
            self.bounds.max_code_range,
            self.bounds.max_stream_bytes,
            self.bounds.min_dash_period,
            self.bounds.max_annotations,
            self.bounds.max_render_pixels,
            self.bounds.max_render_bytes,
            self.bounds.max_unpacked_bytes,
        )
    }
}

fn checked_timeout(timeout: Option<f64>) -> PyResult<Option<f64>> {
    match timeout {
        Some(seconds) if !(seconds.is_finite() && seconds > 0.0) => Err(PyValueError::new_err(
            "timeout must be a finite number of seconds > 0",
        )),
        other => Ok(other),
    }
}

impl Limits {
    /// The bounds, the deadline counted from now.
    pub(crate) fn counted_from_now(&self) -> pdf::Limits {
        match self.timeout {
            Some(seconds) => self.bounds.timeout(Duration::from_secs_f64(seconds)),
            None => self.bounds,
        }
    }
}

pub(crate) fn options(
    password: Option<String>,
    page_count: Option<(usize, usize)>,
    limits: Option<&Limits>,
) -> pdf::OpenOptions {
    let mut options = pdf::OpenOptions::default();
    if let Some(password) = password {
        options = options.password(password);
    }
    if let Some((min, max)) = page_count {
        options = options.page_count(min..=max);
    }
    if let Some(limits) = limits {
        options = options.limits(limits.counted_from_now());
    }
    options
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Limits>()?;
    Ok(())
}
