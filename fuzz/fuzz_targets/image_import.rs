//! REQ-19-004: dekodery obrazów nie mogą spanikować ani zużyć całej pamięci na dowolnych danych.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // limit pikseli jak w imporcie, tylko mniejszy: przebieg ma sprawdzić wiele plików
    let _ = bc_image::embed_limited(data, 4_000_000);
});
