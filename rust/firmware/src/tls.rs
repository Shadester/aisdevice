//! TLS 1.3 to Open Waters with the certificate chain and host name verified against ISRG Root X2.

/// The only trust anchor: Let's Encrypt's ECDSA root. Open Waters' chain is leaf <- YE1 <- Root YE <- ISRG Root X2.
pub const ROOT: &[u8] = include_bytes!("../certs/isrg-root-x2.der");

/// DNS + TCP + TLS 1.3 handshake with the server certificate chain and name verified against `ROOT`. Certificate dates are
/// not checked: there is no clock yet (NTP would add one).
macro_rules! open_tls {
    ($stack:expr, $tls:ident) => {
        let addr = *$stack.dns_query(HOST, DnsQueryType::A).await.map_err(|_| "dns")?.first().ok_or("dns empty")?;
        info!("{HOST} = {addr}");
        let mut tcp_rx = crate::mem::psram(4096);
        let mut tcp_tx = crate::mem::psram(2048);
        let mut socket = TcpSocket::new($stack, &mut tcp_rx, &mut tcp_tx);
        socket.set_timeout(Some(Duration::from_secs(60)));
        socket.connect((addr, 443)).await.map_err(|_| "tcp connect")?;
        info!("tcp connected");
        let mut read_buf = crate::mem::psram(16640);
        let mut write_buf = crate::mem::psram(2048);
        let config = TlsConfig::new().with_server_name(HOST);
        let mut $tls = TlsConnection::<_, Aes128GcmSha256>::new(socket, &mut read_buf, &mut write_buf);
        let verifier: CertVerifier<Aes128GcmSha256, InsecureIgnoreDates, 4096> = CertVerifier::new(Certificate::X509(crate::tls::ROOT));
        let t0 = Instant::now();
        $tls.open(TlsContext::new(&config, verifier)).await.map_err(|e| {
            warn!("tls: {e:?}");
            crate::status::TLS_FAIL.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            "tls handshake"
        })?;
        info!("tls up, certificate verified ({} ms)", t0.elapsed().as_millis());
        crate::status::TLS_MS.store(t0.elapsed().as_millis() as u32, core::sync::atomic::Ordering::Relaxed);
    };
}

