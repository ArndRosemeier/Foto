import { mount } from 'svelte';
import '../styles.css';
import Phone from './Phone.svelte';

mount(Phone, { target: document.getElementById('app')! });
