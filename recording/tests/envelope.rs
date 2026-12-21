use isds_recording::{Error, single_frame};

#[test]
fn tiny_envelopes_cannot_request_large_decoder_buffers() {
    let mut bytes = b"ISDSREC\n\x01\0\x01\0\0\0\x01".to_vec();
    assert!(matches!(single_frame(&bytes), Err(Error::Incomplete)));
    bytes[14] = 0;
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&[2, 0, 0, 0, 1]);
    assert!(matches!(single_frame(&bytes), Err(Error::Invalid)));
    bytes[19] = 1;
    assert!(matches!(single_frame(&bytes), Err(Error::Invalid)));
}
