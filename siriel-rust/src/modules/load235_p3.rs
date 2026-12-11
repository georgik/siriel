// Part 3 -- [TEXT]/[VEC] tables, the big load_level_map(), and save_map/map.
// Concatenate AFTER l235_p2.rs.
// ===========================================================================

// st_mie_w(z, l, v) : st.mie[z][l] = v   (mie is mie[40][27]; flat z*27+l).
macro_rules! st_mie_w {
    ($z:expr, $l:expr, $v:expr) => {{
        unsafe {
            let _v = $v as u8;
            ptr::addr_of_mut!(st.mie)
                .cast::<u8>()
                .add(($z as usize) * 27 + ($l as usize))
                .write(_v);
        }
    }};
}

static EMPTY_CSTR: [u8; 1] = [0];

// uloz_text_c(s, n) : store the script of a [TEXT]=n,<script>; line at index n.
#[no_mangle]
pub extern "C" fn uloz_text_c(s: *const c_char, n: c_ushort) {
    unsafe {
        if n >= 1 && n as usize <= MAX_TEXT_LINES {
            let t = ptr::addr_of_mut!(g_text).as_mut().unwrap();
            let src = CStr::from_ptr(s).to_bytes();
            let mut i = 0usize;
            while i < src.len() && i < TEXT_LEN - 1 {
                t[n as usize][i] = src[i];
                i += 1;
            }
            t[n as usize][i] = 0;
        }
    }
}

// vrat_text(n, dst, sz) : return the script stored at index n.
#[no_mangle]
pub extern "C" fn vrat_text(n: c_ushort, dst: *mut c_char, sz: c_int) {
    unsafe {
        if n >= 1 && n as usize <= MAX_TEXT_LINES && sz > 0 {
            let src = (*ptr::addr_of!(g_text))[n as usize];
            c_strncpy(dst, src.as_ptr() as *const c_char, (sz - 1) as usize);
        } else if sz > 0 {
            ptr::addr_of_mut!(*dst).write(0);
        }
    }
}

// uloz_nazov_c(s, f) : store the pickable item name at index f (20-byte slot).
#[no_mangle]
pub extern "C" fn uloz_nazov_c(s: *const c_char, f: c_ushort) {
    unsafe {
        if f >= 1 && f as usize <= MAX_NAZOV {
            let t = ptr::addr_of_mut!(g_nazov).as_mut().unwrap();
            let src = CStr::from_ptr(s).to_bytes();
            let mut i = 0usize;
            while i < src.len() && i < 20 {
                t[f as usize][i] = src[i];
                i += 1;
            }
            while i < 20 { t[f as usize][i] = 0; i += 1; }
        }
    }
}

// vatr_nazov_c(f) : return the name stored at index f (empty when out of range).
#[no_mangle]
pub extern "C" fn vatr_nazov_c(f: c_ushort) -> *const c_char {
    unsafe {
        if f >= 1 && f as usize <= MAX_NAZOV {
            (&(*ptr::addr_of!(g_nazov))[f as usize]).as_ptr() as *const c_char
        } else {
            EMPTY_CSTR.as_ptr() as *const c_char
        }
    }
}

// ===========================================================================
// load_level_map(dat, sub) -- the full per-level loader (LOAD235.PAS
// load_predmet2): loads the <sub> block, applies dekoduj(+2), scans the
// [KEYWORD]= lines, and dispatches each to vec^[] objects, the [MAPA]/[MAPX]
// grids, the START position, and the rest of st / g_cfg.
// ===========================================================================
#[no_mangle]
pub extern "C" fn load_level_map(dat: *const c_char, sub: *const c_char) {
    unsafe {
        let mut buf = [0u8; MAXLEN_LEVEL + 1];
        let mut line = [0u8; MAXLEN_LEVEL + 1];
        let mut cxa: c_int = 0;
        let mut f: c_int = 0;
        let mut l: c_ushort = 0;          /* vec^[] index */
        let mut aktual: c_ushort = 1;     /* STARTMAP */
        let mut sx = [0u8; 512];
        let mut reloaded: c_int = 0;

        // st := empty; st.stav := 1
        ptr::addr_of_mut!(st).write(TStage::default());
        ptr::addr_of_mut!(st.stav).write(1);
        // set_def defaults
        ptr::addr_of_mut!(g_invisible).write(255);
        ptr::addr_of_mut!(g_inusable).write(0);
        ptr::addr_of_mut!(completer).write(1);

        // sub carries a leading '>' when it is levely^.lev[f].subor (">M1").
        let sub_ptr = if ptr::addr_of!(*sub).read() == b'>' as c_char { sub.add(1) } else { sub };

        // loadblock_array
        if dat_load_array(dat, sub_ptr, buf.as_mut_ptr(), buf.len() as c_int) <= 0 { return; }

        // dekoduj(+2)
        while f <= MAXLEN_LEVEL as c_int {
            if buf[f as usize] != 0 {
                buf[f as usize] = (buf[f as usize] as c_int + 2) as u8;
            }
            f += 1;
        }

        // fresh [TEXT] / [VEC] tables
        ptr::write_bytes(
            ptr::addr_of_mut!(g_text) as *mut u8,
            0,
            core::mem::size_of::<[[u8; TEXT_LEN]; MAX_TEXT_LINES + 1]>(),
        );
        ptr::write_bytes(
            ptr::addr_of_mut!(g_nazov) as *mut u8,
            0,
            core::mem::size_of::<[[u8; 21]; MAX_NAZOV + 1]>(),
        );

        g_n_priechody = 0;
        g_n_lift = 0;

        cxa = 0;

        while cxa <= MAXLEN_LEVEL as c_int && buf[cxa as usize] != 0 {
            let mut sl: c_int = 0;
            let mut name = [0u8; 64];

            count = 1;

            // line reader  (C: `line[sl++] = buf[cxa++];` — sl MUST advance)
            loop {
                if cxa > MAXLEN_LEVEL as c_int { break; }
                line[sl as usize] = buf[cxa as usize];
                sl += 1;
                cxa += 1;
                if cxa > MAXLEN_LEVEL as c_int
                    || buf[cxa as usize] == 13
                    || buf[cxa as usize] == 10
                    || buf[cxa as usize] == 0
                {
                    break;
                }
            }
            if cxa <= MAXLEN_LEVEL as c_int && buf[cxa as usize] == 10 { cxa += 1; }
            line[sl as usize] = 0;

            get_name_normal(line.as_ptr() as *const c_char, name.as_mut_ptr() as *mut c_char, 64);
            if name[0] == 0 { continue; }
            upcased(name.as_mut_ptr() as *mut c_char);

            let nm = name.as_ptr() as *const c_char;

            // Z object
            if name[0] == b'Z' as u8 && defined(nm) == 0 {
                let mut lm: c_long = 0;
                let mut fv = [0u8; 512];
                let v: &mut TPredmet = &mut (*ptr::addr_of_mut!(g_vec))[(l + 1) as usize];
                l += 1;
                g_nahrane_veci = l;
                val(nm, &mut lm);
                ptr::addr_of_mut!(v.inf1).write(lm as u16);
                set_meno(v, nm);
                get_funk(line.as_ptr() as *const c_char, fv.as_mut_ptr() as *mut c_char, 512);
                m16!(fv.as_ptr() as *const c_char, *v, obr);
                m16!(fv.as_ptr() as *const c_char, *v, x);
                m16!(fv.as_ptr() as *const c_char, *v, y);
                v.x = (v.x as usize * 8 + 8) as u16;
                v.y = (v.y as usize * 8 + 8) as u16;
                m16!(fv.as_ptr() as *const c_char, *v, mie);
                if v.c[3] < b'A' as u8 { v.mie = 1; }
                m16!(fv.as_ptr() as *const c_char, *v, take);
                m16!(fv.as_ptr() as *const c_char, *v, inf1);
                v.funk = 0;
                v.useanim = 1;
                v.ox = v.x; v.oy = v.y;
            } else if (name[0] == b'X' as u8 || name[0] == b'Y' as u8) && defined(nm) == 0 {
                prirad(line.as_ptr() as *const c_char, &mut l);
            } else if name[0] == b'W' as u8 && defined(nm) == 0 {
                pridaj2(line.as_ptr() as *const c_char, &mut l, 1);
            } else if name[0] == b'V' as u8 && defined(nm) == 0 {
                let mut fv = [0u8; 512];
                let v: &mut TPredmet = &mut (*ptr::addr_of_mut!(g_vec))[(l + 1) as usize];
                l += 1;
                g_nahrane_veci = l;
                set_meno(v, nm);
                get_funk(line.as_ptr() as *const c_char, fv.as_mut_ptr() as *mut c_char, 512);
                m16!(fv.as_ptr() as *const c_char, *v, obr);
                m16!(fv.as_ptr() as *const c_char, *v, x);
                m16!(fv.as_ptr() as *const c_char, *v, y);
                m16!(fv.as_ptr() as *const c_char, *v, inf7);
                v.x = (v.x as usize * 8 + 8) as u16;
                v.y = (v.y as usize * 8 + 8) as u16;
                v.funk = 0;
                v.useanim = 1;
                v.ox = v.x; v.oy = v.y;
                v.mie = v.c[3] as u16;
                if v.c[3] < b'B' as u8 { v.mie = 1; }
                v.take = 4;
            } else if c_strcmp(nm, cstr!("MAPA")) == 0 {
                // option: read the 39x27 map grid into st.mie.
                // Faithful to C: st.mie[znak][linex] = (unsigned char)(ch-15).
                let mut linex: c_ushort = 0;
                let mut znak: c_ushort = 0;
                let mut ch: c_ushort = 0;
                while linex as usize <= MIE_Y {
                    znak = 0;
                    while znak as usize <= MIE_X {
                        if cxa > MAXLEN_LEVEL as c_int { break; }
                        ch = buf[cxa as usize] as c_ushort;
                        cxa += 1;
                        st_mie_w!(znak, linex, ((ch as i32) - 15) as u8);
                        /* C: unsigned dec(znak) then inc(znak).  At znak==0 the
                           dec underflows to 65535 and the inc wraps back to 0,
                           so the loop CONTINUES (never breaks) -- the trailing
                           CR of each stored row is re-read into the next slot. */
                        if ch == 10 || ch == 13 {
                            znak = znak.wrapping_sub(1);
                        }
                        znak = znak.wrapping_add(1);
                    }
                    linex += 1;
                }
                save_map(1);
                continue;
            } else if c_strcmp(nm, cstr!("VEC")) == 0 {
                let mut m: c_ushort = 0;
                let mut sarr = [0u8; TEXT_LEN];
                let mut sc = [0u8; TEXT_LEN];
                let mut lm: c_long = 0;
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                count = 1;
                mov_num(sx.as_ptr() as *const c_char, &mut lm, &mut count);
                m = lm as c_ushort;
                // s := kill_strings(sx,',')
                let sbytes = CStr::from_ptr(sx.as_ptr() as *const c_char).to_bytes();
                let k: usize = match sbytes.iter().position(|&c| c == b',') {
                    Some(i) => i + 1,
                    None => 0,
                };
                let mut i = 0usize;
                let mut jj = k;
                while jj < sbytes.len() && i < sarr.len() - 1 {
                    sarr[i] = sbytes[jj];
                    i += 1;
                    jj += 1;
                }
                sarr[i] = 0;
                check_lan2(sc.as_mut_ptr() as *mut c_char, sarr.as_ptr() as *const c_char, sc.len() as c_int);
                if sc[0] != 0 {
                    uloz_nazov_c(sc.as_ptr() as *const c_char, m);
                }
                continue;
            } else if c_strcmp(nm, cstr!("MAPX")) == 0 {
                let mut linex: c_ushort = 0;
                let mut znak: c_ushort = 0;
                let mut ch: c_ushort = 0;
                let mut m: c_ushort = 0;
                let mut lm: c_long = 0;
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                val(sx.as_ptr() as *const c_char, &mut lm);
                m = lm as c_ushort;
                while linex as usize <= MIE_Y {
                    znak = 0;
                    while znak as usize <= MIE_X {
                        if cxa > MAXLEN_LEVEL as c_int { break; }
                        ch = buf[cxa as usize] as c_ushort;
                        cxa += 1;
                        st_mie_w!(znak, linex, ((ch as i32) - 15) as u8); // C: (unsigned char)(ch-15)
                        if ch == 10 || ch == 13 {
                            znak = znak.wrapping_sub(1);
                        }
                        znak = znak.wrapping_add(1);
                    }
                    linex += 1;
                }
                save_map(m as u8);
                reloaded = 1;
                continue;
            } else if c_strcmp(nm, cstr!("MENO")) == 0 {
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                c_field_copy(ptr::addr_of_mut!(st.meno).as_mut().unwrap(), sx.as_ptr() as *const c_char);
            } else if c_strcmp(nm, cstr!("OBR")) == 0 {
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                c_field_copy(ptr::addr_of_mut!(st.obr).as_mut().unwrap(), sx.as_ptr() as *const c_char);
            } else if c_strcmp(nm, cstr!("TYP")) == 0 {
                let mut lm: c_long = 0;
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                val(sx.as_ptr() as *const c_char, &mut lm);
                ptr::addr_of_mut!(st.stav).write(lm as u8);
            } else if c_strcmp(nm, cstr!("GRAVITY")) == 0 {
                let mut m: c_long = 0;
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                val(sx.as_ptr() as *const c_char, &mut m);
                let cfg = ptr::addr_of_mut!(g_cfg).as_mut().unwrap();
                cfg.gravity = ((m / 3) + 7) as c_ushort;
            } else if c_strcmp(nm, cstr!("SMARTJUMP")) == 0 {
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                let cfg = ptr::addr_of_mut!(g_cfg).as_mut().unwrap();
                cfg.smart_jump = (c_strcmp(sx.as_ptr() as *const c_char, cstr!("YES")) == 0) as c_int;
            } else if c_strcmp(nm, cstr!("START_ACTION")) == 0 {
                let mut m: c_long = 0;
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                val(sx.as_ptr() as *const c_char, &mut m);
                let cfg = ptr::addr_of_mut!(g_cfg).as_mut().unwrap();
                cfg.start_action = m as u8;
            } else if c_strcmp(nm, cstr!("PRE")) == 0 {
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                if (g_n_priechody as usize) < MAX_PRIECHODY {
                    let mut p: TPortal = TPortal::default();
                    let mut t: c_long = 0;
                    let mut c: c_ushort = 1;
                    let mut r = [0u8; 16];
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); p.f = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); p.mie1 = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); p.x1 = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); p.y1 = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); p.x2 = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); p.y2 = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); p.mie2 = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); p.cx = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); p.cy = t as c_uint;
                    mov_string(sx.as_ptr() as *const c_char, r.as_mut_ptr() as *mut c_char, r.len() as c_int, &mut c);
                    p.used = if r[0] == b'Y' as u8 || r[0] == b'y' as u8 { 1 } else { 0 };
                    let idx = g_n_priechody as usize;
                    let arr = ptr::addr_of_mut!(g_priechody).as_mut().unwrap();
                    arr[idx] = p;
                    (*ptr::addr_of_mut!(g_n_priechody)) += 1;
                }
            } else if c_strcmp(nm, cstr!("LIFT")) == 0 {
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                if (g_n_lift as usize) < MAX_VYTAHY {
                    let mut q: TLift = TLift::default();
                    let mut t: c_long = 0;
                    let mut c: c_ushort = 1;
                    let mut r = [0u8; 16];
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); q.f = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); q.mie = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); q.x1 = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); q.y1 = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); q.x2 = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); q.y2 = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); q.smer = t as c_uint;
                    mov_num(sx.as_ptr() as *const c_char, &mut t, &mut c); q.rychlost = t as c_uint;
                    mov_string(sx.as_ptr() as *const c_char, r.as_mut_ptr() as *mut c_char, r.len() as c_int, &mut c);
                    q.used = if r[0] == b'Y' as u8 || r[0] == b'y' as u8 { 1 } else { 0 };
                    let idx = g_n_lift as usize;
                    let arr = ptr::addr_of_mut!(g_lift).as_mut().unwrap();
                    arr[idx] = q;
                    (*ptr::addr_of_mut!(g_n_lift)) += 1;
                }
            } else if c_strcmp(nm, cstr!("INVISIBLE")) == 0 {
                let mut lm: c_long = 0;
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                val(sx.as_ptr() as *const c_char, &mut lm);
                if lm == 0 { lm = 255; }
                ptr::addr_of_mut!(g_invisible).write(lm as u8);
            } else if c_strcmp(nm, cstr!("TIMER")) == 0 {
                let mut lm: c_long = 0;
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                val(sx.as_ptr() as *const c_char, &mut lm);
                let cfg = ptr::addr_of_mut!(g_cfg).as_mut().unwrap();
                cfg.timer = lm as c_ushort;
            } else if c_strcmp(nm, cstr!("FLISTART")) == 0 {
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                let cfg = ptr::addr_of_mut!(g_cfg).as_mut().unwrap();
                c_field_copy(ptr::addr_of_mut!(cfg.flik_start).as_mut().unwrap(), sx.as_ptr() as *const c_char);
            } else if c_strcmp(nm, cstr!("FLIEND")) == 0 {
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                let cfg = ptr::addr_of_mut!(g_cfg).as_mut().unwrap();
                c_field_copy(ptr::addr_of_mut!(cfg.flik_end).as_mut().unwrap(), sx.as_ptr() as *const c_char);
            } else if c_strcmp(nm, cstr!("ANIMS")) == 0 {
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                let cfg = ptr::addr_of_mut!(g_cfg).as_mut().unwrap();
                cfg.fli_abile = (c_strcmp(sx.as_ptr() as *const c_char, cstr!("YES")) == 0) as c_int;
            } else if c_strcmp(nm, cstr!("FLOOR")) == 0 {
                let mut lm: c_long = 0;
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                val(sx.as_ptr() as *const c_char, &mut lm);
                ptr::addr_of_mut!(g_inusable).write(lm as u8);
            } else if c_strcmp(nm, cstr!("FIRSTMAP")) == 0 {
                let mut lm: c_long = 0;
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                val(sx.as_ptr() as *const c_char, &mut lm);
                if lm > 0 { aktual = lm as c_ushort; }
            } else if c_strcmp(nm, cstr!("START")) == 0 {
                let mut mx: c_long = 0;
                let mut my: c_long = 0;
                get_funk_normal(line.as_ptr() as *const c_char, sx.as_mut_ptr() as *mut c_char, 512);
                count = 1;
                mov_num(sx.as_ptr() as *const c_char, &mut mx, &mut count);
                mov_num(sx.as_ptr() as *const c_char, &mut my, &mut count);
                cc_set_start_pos(mx as c_ushort, my as c_ushort);
            } else if c_strcmp(nm, cstr!("TEXT")) == 0 {
                let mut n: c_long = 0;
                let mut tv = [0u8; 512];
                let mut script = [0u8; TEXT_LEN * 4];
                let mut sc = [0u8; TEXT_LEN];
                get_funk_normal(line.as_ptr() as *const c_char, tv.as_mut_ptr() as *mut c_char, 512);
                count = 1;
                mov_num(tv.as_ptr() as *const c_char, &mut n, &mut count);
                let tbytes = CStr::from_ptr(tv.as_ptr() as *const c_char).to_bytes();
                let k: usize = match tbytes.iter().position(|&c| c == b',') {
                    Some(i) => i + 1,
                    None => 0,
                };
                let mut i = 0usize;
                let mut jj = k;
                while jj < tbytes.len() && i < script.len() - 1 {
                    script[i] = tbytes[jj];
                    i += 1;
                    jj += 1;
                }
                script[i] = 0;
                check_lan2(sc.as_mut_ptr() as *mut c_char, script.as_ptr() as *const c_char, sc.len() as c_int);
                if sc[0] != 0 && n >= 1 && n as usize <= MAX_TEXT_LINES {
                    uloz_text_c(sc.as_ptr() as *const c_char, n as c_ushort);
                }
            }
            cxa += 1;
        }

        if reloaded != 0 { load_map(aktual as u8); }
        g_miestnost = if aktual > 1 { (aktual + 126) as c_ushort } else { 1 };
    }
}

// ===========================================================================
// save_map / load_map -- move the 40x27 tile-index grid to/from map_buf.
// ===========================================================================
#[no_mangle]
pub extern "C" fn save_map(num: u8) {
    unsafe {
    if num > 0 {
        let num = num as usize - 1;
        let stv = ptr::addr_of!(st).read();
        let mb = ptr::addr_of_mut!(map_buf).as_mut().unwrap();
        let mut f: c_int = 0;
        while f <= 26 {
            let mut s = [0u8; 40];
            let mut ff: c_int = 0;
            while ff <= 39 {
                s[ff as usize] = stv.mie[ff as usize][f as usize];
                ff += 1;
            }
            let off = (40 * 27 * num) + (40 * f as usize);
            mb[off..off + 40].copy_from_slice(&s);
            f += 1;
        }
    }
    }
}

#[no_mangle]
pub extern "C" fn load_map(num: u8) {
    unsafe {
    if num > 0 {
        let num = num as usize - 1;
        let mb = ptr::addr_of!(map_buf).read();
        let stref = &mut *ptr::addr_of_mut!(st);
        let mut f: c_int = 0;
        while f <= 26 {
            let off = (40 * 27 * num) + (40 * f as usize);
            let mut s = [0u8; 40];
            let mut i = 0usize;
            while i < 40 {
                s[i] = mb[off + i];
                i += 1;
            }
            let mut ff: c_int = 0;
            while ff <= 39 {
                stref.mie[ff as usize][f as usize] = s[ff as usize];
                ff += 1;
            }
            f += 1;
        }
    }
    }
}
