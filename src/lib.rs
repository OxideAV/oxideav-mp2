//! # oxideav-mp2
//!
//! Pure-Rust **MPEG-1 / MPEG-2 LSF Audio Layer II** (MP2 / MUSICAM)
//! codec, clean-room rebuilt against ISO/IEC 11172-3 (1993) and the
//! §2.4 / Annex B / Annex C low-sampling-rate extension of ISO/IEC
//! 13818-3 (1997).
//!
//! ## Status
//!
//! Clean-room rebuild (started 2026-05-25). The decoder is now complete
//! end-to-end (frame → PCM) and validated against a real Layer II
//! fixture to within the ISO floating-point-filterbank conformance
//! bound (max abs ≤ 1 LSB; see `tests/layer2_pcm_conformance.rs`); the
//! encoder is built through frame assembly. Every numeric table is read
//! only from the staged ISO/IEC 11172-3 / 13818-3 Annexes. The prior
//! implementation was retired under the workspace clean-room policy
//! because its bit-allocation and synthesis-window data tables had been
//! transcribed from external library source rather than read from the
//! ISO/IEC specification; master history was force-erased on 2026-05-24
//! per the Hat-3 cold-enforcement procedure.
//!
//! ## What works today
//!
//! * **Frame header** (§2.4.1.3 / §2.4.2.3): the 32-bit Layer II header
//!   is parsed into the typed [`FrameHeader`] struct. All
//!   §2.4.2.3 validation is enforced up-front:
//!   - syncword (`'1111 1111 1111'`), `ID == 1` (MPEG-1), and
//!     `layer == '10'` are checked before any other field is read;
//!   - the Layer II `bitrate_index` ladder (32 / 48 / 56 / 64 / 80 /
//!     96 / 112 / 128 / 160 / 192 / 224 / 256 / 320 / 384 kbit/s,
//!     PDF page 21) and the `sampling_frequency` table (44.1 / 48 /
//!     32 kHz, PDF page 21) are decoded — forbidden (`'1111'`),
//!     free-format (`'0000'`), and reserved (`'11'`) codes are
//!     rejected explicitly;
//!   - the §2.4.2.3 "For Layer II, not all combinations of total
//!     bitrate and mode are allowed" matrix is enforced (32/48/56/80
//!     kbit/s = single_channel only; 224/256/320/384 kbit/s = no
//!     single_channel);
//!   - the `emphasis` `'10'` reserved code is rejected;
//!   - [`FrameHeader::frame_size_bytes`] returns the §2.4.3.1
//!     `N = floor(144 · bitrate / Fs) + padding_bit` byte count
//!     (Layer II uses one byte per slot per §2.4.2.1);
//!   - [`find_sync`] locates the byte-aligned 12-bit syncword in a
//!     buffer for cold synchronisation per §2.4.3.1.
//! * **Annex B Table 3-B.1** "Layer I, II scalefactors": the 63
//!   multipliers used by §2.4.3.3.3 to rescale requantized samples
//!   are tabulated in [`tables::SCALEFACTORS`] and self-checked
//!   against the closed-form `scalefactor[i] = 2^((3 − i) / 3)`.
//!
//! * **§2.4.1.6 / §2.4.3.3.1..3 audio-data side info**
//!   ([`audio_data`] module): the per-frame bit-allocation +
//!   scalefactor-selection-information + scalefactor loops are parsed
//!   into a typed [`audio_data::AudioData`] struct. Bit allocation
//!   indexes into Tables 3-B.2a..d via the
//!   [`bitalloc::BitAllocTable`] selected by the
//!   `(sample_rate, per-channel bitrate)` rule from §2.4.2.3; scfsi
//!   schedules are typed by [`audio_data::Scfsi`]; on-wire scalefactor
//!   indices (1, 2, or 3 per subband per channel depending on scfsi)
//!   are expanded across the three granules per the §2.4.2.3 schedule.
//!
//! * **§2.4.3.3.4 sample requantization** ([`requant`] module): turns a
//!   bitstream sample code into a normalized fractional value `s''`.
//!   [`requant::degroup`] runs the §2.4.3.3.4 radix-`nlevels`
//!   degrouping for grouped classes (`nb_steps ∈ {3, 5, 9}`);
//!   [`requant::requantize_code`] performs the MSB inversion + two's
//!   complement fractional interpretation + the `s'' = C * (s''' + D)`
//!   linear formula with the Table 3-B.4 `C` / `D` constants;
//!   [`requant::read_triplet`] reads one (subband, granule) triplet
//!   from the bitstream; [`requant::requantize_scaled`] layers the
//!   §2.4.3.3.3 Table 3-B.1 rescaling (`s' = factor * s''`) on top.
//!
//! * **§2.4.1.4 / §2.4.3.1 CRC-16** ([`crc`] module): the
//!   `G(X) = X^16 + X^15 + X^2 + 1` shift register with initial state
//!   `0xFFFF` is implemented as a primitive that both the decoder
//!   (verify) and the encoder (emit) can drive. The Layer II
//!   protected-field set per Annex B Table B.5 (header bits 16…31 +
//!   bit allocation + scfsi) is wrapped by [`crc16_layer2`] and
//!   [`verify_layer2_crc`]; the granular per-bit / per-field
//!   primitives [`crc16_step`], [`crc16_update_bits`], and
//!   [`crc16_update_packed`] are exposed for the encoder's streaming
//!   accumulation.
//!
//! * **§2.4.3.2 / §2.4.3.3.5 polyphase synthesis filterbank**
//!   ([`synthesis`] module): one Annex A Figure A.2 invocation
//!   (`shift V` → `matrix V = N * S` → `build U` → `window W = U * D`
//!   → `S_j = sum_{i = 0..16} W[j + 32 * i]`) consumes one
//!   32-vector of subband samples and produces one 32-vector of
//!   reconstructed PCM samples in the §2.4.3.4.7.1 nominal `[-1, +1]`
//!   range. The N_ik matrix is precomputed at construction from the
//!   §2.4.3.3.5 closed form
//!   `N_ik = cos[(16 + i)(2k + 1) * pi / 64]`; the 512 `D[i]`
//!   synthesis-window coefficients are read verbatim from Annex B
//!   Table 3-B.3 (PDF pages 50-52) into
//!   [`tables_synthesis::D`]. Caller-side resets are exposed via
//!   [`SynthesisFilterbank::reset`].
//!
//! * **§2.4.1.6 / §2.4.3.1 / §2.4.3.2 frame-level decode loop**
//!   ([`frame`] module): [`frame::decode_frame`] consumes one
//!   complete Layer II frame from a buffer, drives the
//!   `for (gr, sb, ch)` triplet loop through
//!   [`requant::read_triplet`], applies the §2.4.3.3.3 scalefactor
//!   rescaling per the
//!   `scalefactor_granule = sample_granule / 4` partition (§2.4.2.3),
//!   pushes the 36 successive 32-vectors of subband samples per
//!   channel through a [`SynthesisFilterbank`], and emits 1152 PCM
//!   samples per channel ([`frame::PCM_SAMPLES_PER_CHANNEL`]). When
//!   `protection_bit == 0` the §2.4.3.1 CRC-16 over the protected
//!   region (Annex B Table B.5) is verified via [`crc16_layer2`];
//!   mismatches raise [`frame::FrameError::CrcMismatch`]. A
//!   per-stream [`frame::FrameDecodeState`] threads the polyphase
//!   filterbank's V ring buffer across successive frames per Annex A
//!   Figure A.2 footnote 1. [`frame::decode_all_frames`] chains
//!   successive frames until the input buffer is exhausted. The whole
//!   chain is validated end-to-end against a real
//!   `layer2-stereo-44100-192kbps` fixture
//!   (`tests/layer2_pcm_conformance.rs`): decoded sample count is exact
//!   and the per-sample error stays within the ISO floating-point
//!   filterbank conformance bound (max abs ≤ 1 LSB, rms < 0.6 LSB).
//!
//! * **§C.1.3 Annex C polyphase analysis filterbank** ([`analysis`]
//!   module): the encoder's time-reversed dual of the §2.4.3.3.5
//!   decoder filterbank. One [`AnalysisFilterbank::push_audio`] call
//!   consumes one 32-vector of PCM input samples and produces one
//!   32-vector of subband samples through the documented
//!   `shift X` → `insert 32 most-recent samples` → `window Z = X * C`
//!   → `Y_i = sum_{j = 0..8} Z[i + 64 * j]` →
//!   `S_i = sum_{k = 0..64} M_ik * Y_k` pipeline. The 32x64 `M_ik`
//!   matrix is precomputed at construction from the §C.1.3 closed
//!   form `M_ik = cos[(2i + 1)(k - 16) * pi / 64]`; the 512 `C[i]`
//!   analysis-window coefficients are read verbatim from Annex C
//!   Table C.1 (PDF pages 67-69) into [`tables_analysis::C`]. The
//!   spec-paired filterbank-window identity `D[i] == 32 * C[i]` is
//!   honoured to within 1 ULP at the 9-decimal-digit grid (cross-
//!   checked by `tables_analysis::tests::c_matches_d_over_32_within_rounding`).
//!
//! * **§2.4.3.3.4 encoder sub-band sample quantizer**
//!   ([`encoder_samples`] module). [`quantize_sample`] inverts the
//!   normative decode mapping: divide out the Table 3-B.4 linear
//!   formula (`s''' = s''/C − D`), clamp into the legal `k` range
//!   for the active class (ungrouped: `[−2^(n−1), 2^(n−1) − 1]`;
//!   grouped: `[−2^(n−1), nb_steps − 1 − 2^(n−1)]`), encode as
//!   `n`-bit two's complement, then re-invert the MSB to match
//!   [`crate::requant::requantize_code`]'s consumption. For grouped
//!   classes the three per-triplet digits are packed via the radix-
//!   `nlevels` rule (the inverse of [`crate::requant::degroup`]).
//!   [`write_triplet`] / [`write_triplet_scaled`] drive a
//!   `oxideav_core::bits::BitWriter` through one (subband, granule)
//!   triplet, advancing it by the same
//!   bit count [`crate::requant::read_triplet`] would consume.
//!
//! * **§C.1.5.2.7 encoder iterative bit-allocator**
//!   ([`encoder_bit_allocator`] module). [`allocate_bits`] runs the
//!   informative Annex C iterative loop end-to-end against a
//!   per-(channel, sub-band) signal-to-mask ratio table
//!   ([`encoder_bit_allocator::SmrTable`]) supplied by the caller
//!   (typically the §D.1 / §D.2 psychoacoustic model). It returns an
//!   [`AudioData`] whose `nb_steps` field is populated and ready to be
//!   fed to [`compute_scalefactors`] → [`select_scfsi`] →
//!   [`write_audio_data`]. [`fixed_bit_budget`] surfaces the constant
//!   bit-budget terms (`bhdr`, `bcrc`, `bbal`) the iteration starts
//!   from; [`snr_db`] reads the Annex C Table C.5
//!   "Layer II Signal-to-Noise Ratios" entry for a given `nb_steps`;
//!   [`sample_bits_for`] returns the per-frame sample-codeword bit
//!   cost the iteration charges when an `nb_steps` decision is taken.
//!
//! * **§2.4 / Annex C frame-level encode loop** ([`encoder_frame`]
//!   module). [`encode_frame(header, pcm, smr_db, banc)`] pulls the
//!   prior encoder stages together: analysis filterbank →
//!   per-(channel, sub-band, granule) scalefactor extraction →
//!   §C.1.5.2.7 bit allocation against the supplied SMR table →
//!   §C.1.5.2.5 / Table C.4 scfsi selection → §2.4.1.6 audio-data
//!   section + §2.4.3.3.4 sample codewords → §2.4.3.1 CRC patch (when
//!   `protection_bit == 0`), returning a `Vec<u8>` of exactly
//!   `header.frame_size_bytes()` bytes. [`encode_frame_with`] takes
//!   a persistent [`EncodeFrameState`] so the §C.1.3 X ring buffer
//!   persists across successive frames (the encoder dual of
//!   [`frame::FrameDecodeState`]). The emitted frame round-trips
//!   through [`frame::decode_frame`] for stereo, single-channel, and
//!   joint-stereo headers, with and without the optional CRC slot;
//!   flipping any payload bit afterwards makes the decoder reject
//!   the frame via [`frame::FrameError::CrcMismatch`]. Varying the
//!   per-(channel, sub-band) SMR table redirects the §C.1.5.2.7
//!   allocator's spend toward the boosted sub-bands.
//!
//! * **§2.4.1.8 `ancillary_data()` emission** on the encoder
//!   ([`encoder_frame`] module). [`encode_frame_with_ancillary`] and
//!   [`encode_frame_with_state_and_ancillary`] accept an `ancillary:
//!   &[u8]` payload and copy it into the §2.4.2.1 frame tail that
//!   begins immediately after the §2.4.1.6 audio-data + §2.4.3.3.4
//!   sample-codeword region (the copy starts on the next byte
//!   boundary so the tail is byte-granular). The §C.1.5.2.7 `banc`
//!   reservation still steers the allocator — pass
//!   `banc >= ancillary.len() * 8` to guarantee the tail is wide
//!   enough. Over-long payloads surface
//!   [`EncodeError::AncillaryTooLarge`] carrying both the actual
//!   tail capacity (`space`) and the rejected length (`got`). The
//!   §2.4.3.1 CRC patch is byte-identical between the empty-
//!   ancillary and non-empty-ancillary frames — Annex B Table B.5
//!   does not protect the §2.4.1.8 tail.
//!
//! * **§D.1 Model-1 and §D.2 Model-2 auto-SMR encode paths** ([`psy`]
//!   module + [`encoder_frame`]). The encoder no longer requires the
//!   caller to supply an [`encoder_bit_allocator::SmrTable`]; it can
//!   derive the §C.1.5.2.7 allocator's per-(channel, sub-band) SMR
//!   table from the frame's PCM via *either* of Annex D's two example
//!   psychoacoustic models:
//!   - **Model 1** (§D.1) — the tonal / non-tonal masker model, driven
//!     by [`encode_frame_auto`] / [`encode_frame_auto_with`] /
//!     [`encode_all_frames`].
//!   - **Model 2** (§D.2) — the unpredictability-driven model that for
//!     Layer II runs its threshold generator *twice per 1152-sample
//!     coder frame* and keeps the more stringent of each pair of ratios
//!     (§D.2.1), driven by [`encode_frame_auto_model2`] /
//!     [`encode_all_frames_model2`]. Model 2 is **stateful** (a rolling
//!     two-block spectral predictor + a 448-sample inter-call carry per
//!     channel), threaded through the same [`EncodeFrameState`] as the
//!     §C.1.3 analysis filterbank's X ring buffer so the rolling
//!     history stays continuous across frames.
//!
//!   Both models are perceptually active at **all six** Layer II
//!   sampling rates: the MPEG-1 rates (32 / 44,1 / 48 kHz) via the
//!   ISO/IEC 11172-3 Annex D tables, and the MPEG-2 LSF rates (16 /
//!   22,05 / 24 kHz) via ISO/IEC 13818-3's **own** Annex D
//!   ("Psychoacoustic model 1/2 for Lower Sampling Frequencies") —
//!   its Layer II threshold-in-quiet / critical-band tables live in
//!   [`tables_lsf`], its Model-2 calculation partitions in
//!   [`tables_model2`]. For a caller-supplied table, the explicit
//!   [`encode_frame`] / [`encode_all_frames_with_smr`] paths remain.

#![warn(missing_debug_implementations)]

use oxideav_core::RuntimeContext;

#[doc(hidden)]
pub mod analysis;
#[doc(hidden)]
pub mod audio_data;
#[doc(hidden)]
pub mod bitalloc;
pub mod codec_decoder;
pub mod codec_encoder;
#[doc(hidden)]
pub mod crc;
#[doc(hidden)]
pub mod deemphasis;
#[doc(hidden)]
pub mod encoder_bit_allocator;
#[doc(hidden)]
pub mod encoder_frame;
#[doc(hidden)]
pub mod encoder_samples;
#[doc(hidden)]
pub mod encoder_scalefactors;
#[doc(hidden)]
pub mod encoder_scfsi;
pub mod frame;
#[doc(hidden)]
pub mod freeformat;
pub mod header;
#[doc(hidden)]
pub mod j17;
pub mod mc;
pub mod mc_encode;
#[doc(hidden)]
pub mod psy;
#[doc(hidden)]
pub mod requant;
#[doc(hidden)]
pub mod surround;
#[doc(hidden)]
pub mod synthesis;
#[doc(hidden)]
pub mod tables;
#[doc(hidden)]
pub mod tables_analysis;
#[doc(hidden)]
pub mod tables_d2;
#[doc(hidden)]
pub mod tables_lsf;
#[doc(hidden)]
pub mod tables_model2;
#[doc(hidden)]
pub mod tables_synthesis;

#[doc(hidden)]
pub use analysis::{AnalysisFilterbank, NUM_SUBBANDS as ANALYSIS_NUM_SUBBANDS, X_BUF_LEN};
#[doc(hidden)]
pub use audio_data::{
    AudioData, AudioDataError, AudioDataWriteError, MAX_CHANNELS, Scfsi, parse_audio_data,
    parse_audio_data_with_section_bits, write_audio_data, write_audio_data_with_section_bits,
};
#[doc(hidden)]
pub use bitalloc::{
    BitAllocTable, NUM_SUBBANDS, QuantClass, bitrate_per_channel_kbps, class_of_quantization,
    is_grouped, select_table,
};
pub use codec_decoder::{
    CODEC_ID_STR, Mp2CoreDecoder, WAVE_FORMAT_MPEG, make_decoder, register_codecs,
};
pub use codec_encoder::{Mp2CoreEncoder, default_bitrate_bps, make_encoder};
#[doc(hidden)]
pub use crc::{
    INIT_STATE as CRC_INIT_STATE, crc16_layer2, crc16_step, crc16_update_bits, crc16_update_packed,
    verify_layer2_crc,
};
#[doc(hidden)]
pub use deemphasis::{DeEmphasis, PreEmphasis, Section, TAU1_50US, TAU2_15US};
#[doc(hidden)]
pub use encoder_bit_allocator::{
    BitAllocError, CRC_BITS, FixedBitBudget, HEADER_BITS, SCFSI_BITS_PER_SLOT, SmrTable,
    WORST_CASE_SCALEFACTOR_BITS_PER_SLOT, allocate_bits, available_data_bits, demand_bits,
    fixed_bit_budget, sample_bits_for, snr_db,
};
#[doc(hidden)]
pub use encoder_frame::alias_cancellation_guard;
#[doc(hidden)]
pub use encoder_frame::{
    ALIAS_GUARD_DB, EncodeError, EncodeFrameState, MODEL1_WINDOW_DELAY_SAMPLES,
    choose_stereo_coding, encode_all_frames, encode_all_frames_js, encode_all_frames_model2,
    encode_all_frames_with_ancillary, encode_all_frames_with_smr, encode_frame, encode_frame_auto,
    encode_frame_auto_js_model2, encode_frame_auto_js_with, encode_frame_auto_model2,
    encode_frame_auto_with, encode_frame_auto_with_ancillary, encode_frame_with,
    encode_frame_with_ancillary, encode_frame_with_state_and_ancillary,
};
#[doc(hidden)]
pub use encoder_samples::{
    SampleWriteError, quantize_sample, quantize_scaled, write_triplet, write_triplet_scaled,
};
#[doc(hidden)]
pub use encoder_scalefactors::{
    compute_scalefactors, extract_scalefactor_index, pick_scalefactor_index,
};
#[doc(hidden)]
pub use encoder_scfsi::{
    DifferenceClass, ScfsiSelection, TransmissionPattern, classify_difference, select_scfsi,
};
pub use frame::{
    Ancillary, DecodedFrame, FrameDecodeState, FrameError, PCM_SAMPLES_PER_CHANNEL,
    SAMPLE_GRANULES_PER_FRAME, SAMPLES_PER_TRIPLET, decode_all_frames, decode_frame,
    decode_frame_with, decode_frame_with_known_header, decode_free_format_stream, layer2_crc,
};
#[doc(hidden)]
pub use freeformat::{
    FreeFormatError, FreeFormatLayout, bitrate_from_base_slots, header_with_recovered_bitrate,
    measure_base_slots, resolve, rewrite_to_free_format, to_free_format,
};
pub use header::{
    Emphasis, FrameHeader, HeaderError, Mode, ModeExtension, PaddingScheduler, SYNCWORD,
    decode_bitrate, decode_bitrate_lsf, decode_sampling_frequency, decode_sampling_frequency_lsf,
    encode_bitrate, encode_bitrate_lsf, encode_sampling_frequency, encode_sampling_frequency_lsf,
    find_sync, is_layer2_bitrate_mode_allowed,
};
pub use mc::{
    Centre, LFE_SAMPLES_PER_FRAME, McChannel, McConfig, McDecodeState, McDecodedFrame,
    McDecodedStream, McError, McHeader, SBGR_BOUNDS, Surround, decode_mc_frame_with,
    decode_mc_stream, has_mc_extension, sbgr_of_subband,
};
pub use mc_encode::{
    McEncodeConfig, McEncodeError, McEncodeState, encode_mc_all_frames, encode_mc_frame_with,
};
#[doc(hidden)]
pub use psy::{
    FFT_DELAY_COMPENSATION_SHIFT_SAMPLES, IBLEN_LAYER2, LAYER2_FFT_ADDITIONAL_WINDOW_SHIFT_SAMPLES,
    LAYER2_FFT_BINS, LAYER2_FFT_LEN, MASKING_FUNCTION_DZ_HI, MASKING_FUNCTION_DZ_LO, Masker,
    MaskerKind, Model2Layer2State, Model2PredictorState, NUM_SUBBANDS_LAYER2, SPL_FULL_SCALE,
    SPL_PEAK_RMS_CORRECTION_DB, SPL_REFERENCE_LEVEL_DB, SubbandSplMethod,
    TONAL_DECIMATION_WINDOW_BARK, TONALITY_THRESHOLD_DB, annex_d_sampling_rate,
    complex_spectrum_polar_layer2, compute_smr_model1_frame, compute_smr_model2_frame,
    compute_smr_model2_layer2_frame, critical_band_line_ranges, decimate_tonal_maskers,
    fft_line_to_subband_layer2, global_masking_threshold_db, hann_window_layer2,
    individual_masking_threshold_db, is_local_maximum, is_tonal_layer2, is_tonal_layer2_for_rate,
    list_non_tonal_layer2, list_tonal_layer2_for_rate, masker_in_target_window,
    masking_function_vf, masking_index_non_tonal, masking_index_tonal,
    minimum_masking_threshold_subband, model2_hann_window_layer2, non_tonal_band_index,
    non_tonal_spl_db, normalize_to_spl_reference, partition_energy_and_unpredictability,
    power_density_spectrum_layer2, relevant_maskers_for_target_line, scalefactor_spl_term_db,
    signal_to_mask_ratio_subband, sound_pressure_level_subband, tonal_neighbourhood_layer2,
    tonal_neighbourhood_layer2_for_rate, tonal_spl_db, unpredictability_measure,
    zero_tonal_neighbourhood_layer2, zero_tonal_neighbourhood_layer2_for_rate,
};
#[doc(hidden)]
pub use requant::{RequantError, degroup, read_triplet, requantize_code, requantize_scaled};
#[doc(hidden)]
pub use surround::{PHASE_SHIFT_DELAY, PhaseShift90, SurroundProcessor, apply_surround_processing};
#[doc(hidden)]
pub use synthesis::{NUM_SUBBANDS as SYNTH_NUM_SUBBANDS, SynthesisFilterbank, V_BUF_LEN};
#[doc(hidden)]
pub use tables::{SCALEFACTOR_COUNT, SCALEFACTORS};
#[doc(hidden)]
pub use tables_analysis::{C as ANALYSIS_WINDOW, C_LEN as ANALYSIS_WINDOW_LEN};
#[doc(hidden)]
pub use tables_d2::{
    CriticalBandBoundary, SamplingRate as PsyAnnexDSamplingRate, TABLE_D_2D_LAYER_II_32KHZ,
    TABLE_D_2E_LAYER_II_44K1HZ, TABLE_D_2F_LAYER_II_48KHZ,
};
#[doc(hidden)]
pub use tables_lsf::{
    TABLE_LSF_D_1D_LTQ_LAYER_II_16, TABLE_LSF_D_1E_LTQ_LAYER_II_22K05,
    TABLE_LSF_D_1F_LTQ_LAYER_II_24, TABLE_LSF_D_2D_LAYER_II_16KHZ, TABLE_LSF_D_2E_LAYER_II_22K05HZ,
    TABLE_LSF_D_2F_LAYER_II_24KHZ,
};
#[doc(hidden)]
pub use tables_model2::{
    CODER_PARTITION_COUNT, CalcPartition, CoderPartition, TABLE_D_3A_CALC_PARTITION_32KHZ,
    TABLE_D_3B_CALC_PARTITION_44K1HZ, TABLE_D_3C_CALC_PARTITION_48KHZ, TABLE_D_5_CODER_PARTITION,
    TABLE_LSF_D_3A_CALC_PARTITION_24KHZ, TABLE_LSF_D_3B_CALC_PARTITION_22K05HZ,
    TABLE_LSF_D_3C_CALC_PARTITION_16KHZ, calc_partition_table_for_rate, coder_partition_of_line,
    coder_partition_span, convolve_partition_spreading, lsf_abs_threshold_layer2_16,
    lsf_abs_threshold_layer2_22k05, lsf_abs_threshold_layer2_24, normalize_spread_energy,
    renormalize_unpredictability, rnorm_coefficient, spreading_function,
};
#[doc(hidden)]
pub use tables_synthesis::{D as SYNTHESIS_WINDOW, D_LEN as SYNTHESIS_WINDOW_LEN};

/// Crate-local error type. The frame-level decode path is wired up via
/// [`frame::decode_frame`]; [`Error::NotImplemented`] is reserved for
/// the §2.4.1.4 encoder path that has not yet been built.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// A 4-byte Layer II header could not be parsed from the input.
    Header(HeaderError),
    /// The §2.4.1.6 / §2.4.3.3 audio-data side info could not be parsed.
    AudioData(AudioDataError),
    /// The §2.4.1.6 / §2.4.3.2 frame-level decode loop failed.
    Frame(FrameError),
    /// A reachable Layer II decode/encode path that is not yet wired up
    /// (currently: encoder).
    NotImplemented,
}

impl From<HeaderError> for Error {
    fn from(value: HeaderError) -> Self {
        Error::Header(value)
    }
}

impl From<AudioDataError> for Error {
    fn from(value: AudioDataError) -> Self {
        Error::AudioData(value)
    }
}

impl From<FrameError> for Error {
    fn from(value: FrameError) -> Self {
        Error::Frame(value)
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::Header(err) => write!(f, "oxideav-mp2 header error: {err}"),
            Error::AudioData(err) => write!(f, "oxideav-mp2 audio-data error: {err}"),
            Error::Frame(err) => write!(f, "oxideav-mp2 frame error: {err}"),
            Error::NotImplemented => {
                write!(
                    f,
                    "oxideav-mp2: codec path not yet wired up (encoder pending)"
                )
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Header(err) => Some(err),
            Error::AudioData(err) => Some(err),
            Error::Frame(err) => Some(err),
            Error::NotImplemented => None,
        }
    }
}

/// Codec registration: install the MPEG-1 / MPEG-2 LSF Audio Layer II
/// **decoder and encoder** into `ctx`'s codec registry. The decoder
/// factory returns a [`Mp2CoreDecoder`] adapting [`frame::decode_frame_with`]
/// to the framework's packet-in / frame-out [`oxideav_core::Decoder`]
/// trait; the encoder factory returns a [`Mp2CoreEncoder`] adapting
/// [`encode_frame_auto_with`] to the frame-in / packet-out
/// [`oxideav_core::Encoder`] trait. See [`codec_decoder::register_codecs`]
/// for the claimed container tags (`WAVE_FORMAT_MPEG = 0x0050`, Matroska
/// `A_MPEG/L2`) and the §2.4.1.3 layer-field probe used to disambiguate
/// the `0x0050` collision with `oxideav-mp1`.
pub fn register(ctx: &mut RuntimeContext) {
    codec_decoder::register_codecs(&mut ctx.codecs);
}

oxideav_core::register!("mp2", register);
